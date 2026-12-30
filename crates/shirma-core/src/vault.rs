//! Cases: what was replaced with what. Stored only on this computer and only encrypted.

use crate::hide::Replacement;
use crate::lang::{Lang, Take};
use crate::restore::Pin;
use crate::restore::Spelling;
use crate::rules::{Finding, Kind};
use crate::shape::Gone;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::{self, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

const VERSION: u8 = 1;
const NONCE: usize = 24;

const CASE: &str = "case";
/// The Word document the marks belong to.
pub const DOCUMENT: &str = "document";
/// The file as the person gave it, only until it has been read.
pub const SOURCE: &str = "source";
/// The translation, until its data is back.
pub const TRANSLATION: &str = "translation";
/// Finished pieces of an unfinished reading.
pub const PIECE: &str = "piece-";
/// A document changed in Word; the rest of the name tells one change from another.
pub const OWN: &str = "word-";
/// The same document in its other form: see [`Version`].
pub const SECOND: &str = "second";
/// A small picture of a scanned page.
pub const LOOK: &str = "look-";

#[derive(Debug)]
pub enum VaultError {
    Io(io::Error),
    /// The file is damaged or was encrypted on another computer.
    Unreadable,
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{}: {}", crate::texts::VAULT_IO, e.kind()),
            Self::Unreadable => f.write_str(crate::texts::VAULT_UNREADABLE),
        }
    }
}

impl std::error::Error for VaultError {}

impl From<io::Error> for VaultError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// The marks a person reviews.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    pub findings: Vec<Vec<Finding>>,
    pub doubts: Vec<(usize, Range<usize>)>,
    pub unchecked: Vec<Range<usize>>,
    /// Doubts about which the person was warned that hidden data repeats there.
    #[serde(default)]
    pub warned: Vec<(usize, Range<usize>)>,
    /// What the person left visible after that warning, in the form of [`crate::hide::forms`].
    #[serde(default)]
    pub allowed: BTreeSet<String>,
    /// Kinds the person has left visible. Their findings stay in the list, so they can be hidden again.
    #[serde(default)]
    pub open: BTreeSet<Kind>,
    /// Hidden by hand, in lower case: a switch does not open these.
    #[serde(default)]
    pub by_hand: BTreeSet<String>,
    /// Paragraphs changed after the search. Rules have looked at them; the model does so before the file is saved.
    #[serde(default)]
    pub fresh: BTreeSet<usize>,
    /// Values the person has left visible, in lower case.
    #[serde(default)]
    pub left: BTreeSet<String>,
    /// Values that get a key and no made-up words in the file for the translator: see [`crate::hide::identity`].
    #[serde(default)]
    pub keyed: BTreeSet<String>,
}

/// What a Word document made from paper looks like.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Form {
    /// The text with its tables, easy to change.
    #[default]
    Text,
    /// Every thing in its place, as on the page.
    Copy,
}

impl Form {
    /// Earlier versions knew only this one.
    fn older() -> Self {
        Self::Copy
    }
}

/// A document whose reading is not finished yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unread {
    /// Recognises the same file when it is chosen again.
    pub print: String,
    /// How far the reading is, for the list of documents.
    pub page: usize,
    pub pages: usize,
    /// The Word document has been made from the source; only the search is left.
    pub converted: bool,
    /// Making it took long: pages were read from a PDF or from pictures.
    pub costly: bool,
    #[serde(default = "Form::older")]
    pub form: Form,
    #[serde(default)]
    pub take: Take,
    /// The person compares the pages with the original; the search waits for that.
    #[serde(default)]
    pub compare: Option<Compare>,
}

/// How far the person is with comparing the pages of a PDF or a scan with what was read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compare {
    /// The page being looked at, counted from 1.
    pub page: usize,
    pub good: BTreeSet<usize>,
    /// The paragraph where each page begins.
    pub starts: Vec<usize>,
    /// Pages that were read with doubts.
    pub poor: BTreeSet<usize>,
    /// Pages read from a picture: they can be turned and read again.
    pub seen: BTreeSet<usize>,
    /// Quarters of a circle by which the person has turned a page.
    pub turns: BTreeMap<usize, u8>,
    /// Stamps that are not in the document, as [`Form::Text`] wants it.
    #[serde(default)]
    pub stamps: Vec<LeftOut>,
    /// Those of them, by their number, that have corners.
    #[serde(default)]
    pub corners: BTreeSet<usize>,
    /// Only for a paper that says the same in two languages.
    #[serde(default)]
    pub languages: Option<Languages>,
    /// All pages are approved. What to do with the document is not chosen yet.
    #[serde(default)]
    pub agreed: bool,
}

/// The languages of a paper that says the same in each of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Languages {
    pub found: Vec<Lang>,
    /// The one that is in the document, or nothing when all of them are.
    pub taken: Option<Lang>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Left {
    #[default]
    Stamp,
    /// The same text in the other language.
    Language,
    /// Small print under a line, or the number of the page.
    Caption,
}

/// What the original has and the document does not.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LeftOut {
    #[serde(default)]
    pub kind: Left,
    /// Counted from 1.
    pub page: usize,
    /// Left, top, right, bottom as shares of the page. Nothing where the page was straightened so much that a frame
    /// on the original would miss.
    pub place: Option<[f32; 4]>,
}

// A share is never NaN.
impl Eq for LeftOut {}

/// The document is open in Word: the person changes it there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rework {
    /// The name of the working copy in the folder [`Vault::outside`].
    pub file: String,
    /// The copy as it was given: shows whether anything has been changed.
    pub print: String,
}

/// A document read from paper as it was before the first change in Word. Its file stays under [`DOCUMENT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct First {
    pub patches: Vec<Patch>,
    pub review: Review,
    pub reading: String,
    pub looks: Vec<(usize, usize)>,
    pub compare: Compare,
    pub combs: bool,
    #[serde(default)]
    pub trail: Trail,
}

/// What the person has changed on the pages, step by step. It lies in the case, so every step can be taken back after
/// a restart as well.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trail {
    pub done: Vec<Change>,
    /// Taken back; the last one comes first again.
    pub undone: Vec<Change>,
}

/// One step. Its patches are the last ones of the case.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    /// Where the person was.
    pub page: usize,
    pub patches: Vec<Patch>,
    /// Only words have changed: such a step is repeated when a page is read again.
    pub words: bool,
    pub before: Known,
    pub after: Known,
}

/// What is known about the paragraphs by their numbers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    pub unchecked: Vec<Range<usize>>,
    pub starts: Vec<usize>,
    pub looks: Vec<(usize, usize)>,
}

/// The document made from paper in the form that is not shown now, with everything the person did there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub form: Form,
    #[serde(default)]
    pub take: Take,
    pub part: Option<String>,
    pub own: Option<String>,
    pub first: Option<Box<First>>,
    pub patches: Vec<Patch>,
    pub review: Review,
    pub reading: String,
    pub seen: Vec<usize>,
    pub looks: Vec<(usize, usize)>,
    pub compare: Compare,
    pub combs: bool,
    pub trail: Trail,
}

/// A correction of the text: which letters of a part gave way to which. The original on the disk stays as it was, so
/// the case is the only file that changes and a sudden stop leaves either the old text or the new one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Patch {
    pub part: String,
    pub at: usize,
    pub old: String,
    pub new: String,
}

/// Changes of the translation, as [`Patch`]es over the file that was received.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Back {
    pub patches: Vec<Patch>,
    pub gone: Vec<Gone>,
    /// The state before each change, for Undo.
    pub steps: Vec<BackStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackStep {
    /// How many patches there were.
    pub patches: usize,
    /// Paragraphs were removed, moved or added, and not only words changed.
    pub shape: bool,
    pub places: Vec<Pin>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Case {
    /// Seconds since 1970.
    pub created: u64,
    /// Name of the source file: this is how a person recognises the document.
    pub title: String,
    pub lang: Lang,
    pub replacements: Vec<Replacement>,
    /// The replacements of files saved before the marks were changed: their translations may still come back.
    #[serde(default)]
    pub earlier: Vec<Vec<Replacement>>,
    /// Spellings checked by a person: the target language and the table.
    pub spellings: Option<(Lang, Vec<Spelling>)>,
    #[serde(default)]
    pub review: Review,
    /// Pages read from an image: letters and digits there may be wrong.
    #[serde(default)]
    pub seen: Vec<usize>,
    /// The file with made-up data and the finished translation.
    #[serde(default)]
    pub masked: Option<PathBuf>,
    #[serde(default)]
    pub finished: Option<PathBuf>,
    /// Every file the program has made for this document.
    #[serde(default)]
    pub made: Vec<Made>,
    /// False for a case of an earlier version, which remembered only the last files.
    #[serde(default)]
    pub tracked: bool,
    /// Words written in boxes are read as words. False for a case of an earlier version: its marks count otherwise.
    #[serde(default)]
    pub combs: bool,
    /// How the original was read when the marks were made. Empty in cases of earlier versions.
    #[serde(default)]
    pub reading: String,
    #[serde(default)]
    pub unread: Option<Unread>,
    /// Corrections of the text, in the order they were made.
    #[serde(default)]
    pub patches: Vec<Patch>,
    /// The replacements belong to the text with these corrections, not with all of them.
    #[serde(default)]
    pub base: Option<Vec<Patch>>,
    /// Like `earlier`, for files whose places a later correction has removed: each with the corrections of its time.
    #[serde(default)]
    pub frozen: Vec<(Vec<Replacement>, Vec<Patch>)>,
    /// Pages with a stored picture: the number and the paragraph where the page begins.
    #[serde(default)]
    pub looks: Vec<(usize, usize)>,
    /// A translation is stored and its data has not been put back yet.
    #[serde(default)]
    pub returned: bool,
    /// Finished long ago: the text and pictures were removed to free the disk, only the list entry is left.
    #[serde(default)]
    pub light: bool,
    #[serde(default)]
    pub rework: Option<Rework>,
    /// The part that holds the document since it was changed in Word. Every change gets a part of its own, so the
    /// case turns to the new text in one write.
    #[serde(default)]
    pub own: Option<String>,
    #[serde(default)]
    pub first: Option<Box<First>>,
    /// The part that holds the document as it was read, if it is not [`DOCUMENT`].
    #[serde(default)]
    pub part: Option<String>,
    #[serde(default)]
    pub trail: Trail,
    /// What the person has removed. Only what still has its mark in the text can come back: see [`crate::shape`].
    #[serde(default)]
    pub gone: Vec<Gone>,
    /// The one that was shown last is at the end.
    #[serde(default)]
    pub others: Vec<Version>,
    /// What the person has changed in the translation that came back.
    #[serde(default)]
    pub back: Back,
    /// What the person has done with the translation: which value stands where.
    #[serde(default)]
    pub hand: crate::desk::Hand,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Made {
    pub path: PathBuf,
    /// Shows whether somebody has changed the file since then. Empty in cases of earlier versions.
    pub print: String,
}

impl Case {
    /// The part with the document as it was read.
    pub fn base(&self) -> &str {
        self.part.as_deref().unwrap_or(DOCUMENT)
    }

    /// The parts with a document that this case still needs.
    pub fn needed(&self) -> BTreeSet<String> {
        let one = |part: &Option<String>, own: &Option<String>, first: bool| {
            let base = (own.is_none() || first).then(|| part.clone().unwrap_or_else(|| DOCUMENT.into()));
            own.iter().cloned().chain(base).collect::<Vec<_>>()
        };
        let others = self.others.iter().flat_map(|o| one(&o.part, &o.own, o.first.is_some()));
        one(&self.part, &self.own, self.first.is_some()).into_iter().chain(others).collect()
    }

    /// A part for one more version of the document: [`DOCUMENT`] itself is nothing.
    pub fn spare_part(&self) -> Option<String> {
        let used = |part: &Option<String>| self.part == *part || self.others.iter().any(|o| o.part == *part);
        std::iter::once(None).chain((1..).map(|n| Some(format!("{SECOND}{n}")))).find(|p| !used(p)).flatten()
    }

    /// Puts another version of the document in the place of this one.
    pub fn swap(&mut self, new: Version) {
        let Some(unread) = self.unread.as_mut() else { return };
        let Some(compare) = unread.compare.as_mut() else { return };
        let page = compare.page;
        let old = Version {
            form: std::mem::replace(&mut unread.form, new.form),
            take: std::mem::replace(&mut unread.take, new.take),
            part: std::mem::replace(&mut self.part, new.part),
            own: std::mem::replace(&mut self.own, new.own),
            first: std::mem::replace(&mut self.first, new.first),
            patches: std::mem::replace(&mut self.patches, new.patches),
            review: std::mem::replace(&mut self.review, new.review),
            reading: std::mem::replace(&mut self.reading, new.reading),
            seen: std::mem::replace(&mut self.seen, new.seen),
            looks: std::mem::replace(&mut self.looks, new.looks),
            compare: std::mem::replace(compare, Compare { page, agreed: false, ..new.compare }),
            combs: std::mem::replace(&mut self.combs, new.combs),
            trail: std::mem::replace(&mut self.trail, new.trail),
        };
        self.others.push(old);
    }

    pub fn new(title: String, lang: Lang) -> Self {
        Self {
            created: now(),
            title,
            lang,
            replacements: vec![],
            earlier: vec![],
            spellings: None,
            review: Review::default(),
            seen: vec![],
            masked: None,
            finished: None,
            made: vec![],
            tracked: true,
            combs: true,
            reading: String::new(),
            unread: None,
            patches: vec![],
            base: None,
            frozen: vec![],
            looks: vec![],
            returned: false,
            light: false,
            rework: None,
            own: None,
            first: None,
            part: None,
            trail: Trail::default(),
            gone: vec![],
            others: vec![],
            back: Back::default(),
            hand: crate::desk::Hand::default(),
        }
    }

    /// Puts the current replacements aside; `new` takes their place.
    pub fn replace(&mut self, new: Vec<Replacement>) {
        let old = std::mem::replace(&mut self.replacements, new);
        let base = self.base.take();
        self.earlier.retain(|e| *e != self.replacements && *e != old);
        self.frozen.retain(|(e, _)| *e != self.replacements && *e != old);
        if !old.is_empty() && old != self.replacements {
            match base {
                None => self.earlier.push(old),
                Some(patches) => self.frozen.push((old, patches)),
            }
        }
    }

    /// Moves the records of earlier files along with a correction. A record that does not fit the new text keeps
    /// the text of its time. Call it before `patches` change.
    pub fn carry(&mut self, mut to: impl FnMut(&Vec<Replacement>) -> Option<Vec<Replacement>>) {
        for list in std::mem::take(&mut self.earlier) {
            match to(&list) {
                Some(new) => self.earlier.push(new),
                None => self.frozen.push((list, self.patches.clone())),
            }
        }
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub struct Vault {
    dir: PathBuf,
    /// The old key was damaged, so earlier cases cannot be opened any more.
    pub renewed: bool,
    cipher: XChaCha20Poly1305,
}

impl Vault {
    pub fn open(dir: &Path) -> Result<Self, VaultError> {
        create_private_dir(dir)?;
        create_private_dir(&dir.join("cases"))?;
        let path = dir.join("key");
        let old = match std::fs::read(&path) {
            Ok(sealed) => Some(unprotect(&sealed).ok().filter(|key| key.len() == 32)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let renewed = matches!(old, Some(None));
        let key = if let Some(key) = old.flatten() {
            key
        } else {
            if renewed {
                // A new key lets the person go on working. The old one stays nearby: it may still be repaired.
                std::fs::rename(&path, dir.join(format!("key.damaged-{}", now())))?;
            }
            let key = random::<32>()?;
            write_private(&path, &protect(&key)?)?;
            key.to_vec()
        };
        let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|_| VaultError::Unreadable)?;
        Ok(Self { dir: dir.to_path_buf(), renewed, cipher })
    }

    /// Saves the case together with the original. Returns the case id.
    pub fn add(&self, case: &Case, original: &[u8]) -> Result<String, VaultError> {
        let id: String = random::<8>()?.iter().map(|b| format!("{b:02x}")).collect();
        create_private_dir(&self.folder(&id)?)?;
        // An unfinished reading keeps the file as the person gave it; the document appears when it is made.
        let name = if case.unread.is_some() { SOURCE } else { DOCUMENT };
        if let Err(e) = self.seal(&id, name, original).and_then(|()| self.update(&id, case)) {
            // Half a case is of no use and takes the space that is already short.
            let _ = self.delete(&id);
            return Err(e);
        }
        Ok(id)
    }

    /// Can a document of this size be saved here?
    pub fn room(&self, size: usize) -> Result<(), VaultError> {
        let path = self.dir.join("cases").join("room");
        create_private_dir(&self.dir.join("cases"))?;
        let written = (|| {
            let mut file = private().create(true).truncate(true).open(&path)?;
            // In pieces: a large document must not take its size in memory once more.
            let (piece, mut left) = ([0; 65_536], size + 65_536);
            while left > 0 {
                let now = left.min(piece.len());
                file.write_all(&piece[..now])?;
                left -= now;
            }
            file.sync_all()
        })();
        // Also after a failure: the disk is short of space.
        let removed = std::fs::remove_file(&path);
        written?;
        Ok(removed?)
    }

    pub fn update(&self, id: &str, case: &Case) -> Result<(), VaultError> {
        let json = serde_json::to_vec(case).map_err(|_| VaultError::Unreadable)?;
        self.seal(id, CASE, &json)
    }

    pub fn case(&self, id: &str) -> Result<Case, VaultError> {
        let mut case: Case =
            serde_json::from_slice(&self.open_sealed(id, CASE)?).map_err(|_| VaultError::Unreadable)?;
        if !case.tracked {
            for path in [&case.masked, &case.finished].into_iter().flatten() {
                if case.made.iter().all(|m| m.path != *path) {
                    case.made.push(Made { path: path.clone(), print: String::new() });
                }
            }
        }
        Ok(case)
    }

    pub fn document(&self, id: &str, case: &Case) -> Result<Vec<u8>, VaultError> {
        self.open_sealed(id, case.own.as_deref().unwrap_or(case.base()))
    }

    /// Where the working copy for Word lies. It is not encrypted, so it is there only while the person works on it;
    /// the folder of the case is private and goes away together with the case.
    pub fn outside(&self, id: &str) -> Result<PathBuf, VaultError> {
        Ok(self.folder(id)?.join("word"))
    }

    /// Stores something that belongs to the case, encrypted like the rest. It replaces what had this name.
    pub fn put(&self, id: &str, name: &str, data: &[u8]) -> Result<(), VaultError> {
        self.seal(id, name, data)
    }

    pub fn get(&self, id: &str, name: &str) -> Result<Vec<u8>, VaultError> {
        self.open_sealed(id, name)
    }

    /// Names and sizes of everything stored for the case.
    pub fn parts(&self, id: &str) -> Result<Vec<(String, u64)>, VaultError> {
        let files = std::fs::read_dir(self.folder(id)?)?.flatten().filter(|f| f.path().is_file());
        let named = files.map(|f| (f.file_name().to_string_lossy().into_owned(), f.metadata().map_or(0, |m| m.len())));
        Ok(named.collect())
    }

    /// Removes the parts with these names; the case itself always stays.
    pub fn drop_parts(&self, id: &str, which: impl Fn(&str) -> bool) -> Result<(), VaultError> {
        for (name, _) in self.parts(id)?.into_iter().filter(|(n, _)| n != CASE && which(n)) {
            std::fs::remove_file(self.folder(id)?.join(name))?;
        }
        Ok(())
    }

    /// When the case was changed last, in seconds since 1970.
    pub fn touched(&self, id: &str) -> u64 {
        let time = self.folder(id).ok().and_then(|f| std::fs::metadata(f.join(CASE)).ok()?.modified().ok());
        time.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
    }

    /// All readable cases, newest first. A damaged case does not affect the others.
    pub fn list(&self) -> Result<Vec<(String, Case)>, VaultError> {
        let mut out = Vec::new();
        let entries = match std::fs::read_dir(self.dir.join("cases")) {
            // The folder was cleaned from outside: an empty list, and new documents still work.
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
            entries => entries?,
        };
        for entry in entries.flatten() {
            let id = entry.file_name().to_string_lossy().into_owned();
            if let Ok(case) = self.case(&id) {
                out.push((id, case));
            }
        }
        out.sort_by_key(|(id, c)| (std::cmp::Reverse(c.created), id.clone()));
        Ok(out)
    }

    pub fn delete(&self, id: &str) -> Result<(), VaultError> {
        Ok(std::fs::remove_dir_all(self.folder(id)?)?)
    }

    fn folder(&self, id: &str) -> Result<PathBuf, VaultError> {
        // The id comes from the app window: paths like "../" are rejected.
        if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(VaultError::Unreadable);
        }
        Ok(self.dir.join("cases").join(id))
    }

    fn seal(&self, id: &str, name: &str, data: &[u8]) -> Result<(), VaultError> {
        let nonce = random::<NONCE>()?;
        if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(VaultError::Unreadable);
        }
        // The case id and file kind are part of the signature, so files cannot be swapped for one another.
        let aad = format!("{VERSION}/{id}/{name}");
        let body = self
            .cipher
            .encrypt(&XNonce::from(nonce), Payload { msg: data, aad: aad.as_bytes() })
            .map_err(|_| VaultError::Unreadable)?;
        let mut out = Vec::with_capacity(1 + NONCE + body.len());
        out.push(VERSION);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&body);
        write_private(&self.folder(id)?.join(name), &out)
    }

    fn open_sealed(&self, id: &str, name: &str) -> Result<Vec<u8>, VaultError> {
        let data = std::fs::read(self.folder(id)?.join(name))?;
        let (head, body) = data.split_at_checked(1 + NONCE).ok_or(VaultError::Unreadable)?;
        let nonce: [u8; NONCE] = head[1..].try_into().map_err(|_| VaultError::Unreadable)?;
        let aad = format!("{}/{id}/{name}", head[0]);
        self.cipher
            .decrypt(&XNonce::from(nonce), Payload { msg: body, aad: aad.as_bytes() })
            .map_err(|_| VaultError::Unreadable)
    }
}

fn random<const N: usize>() -> Result<[u8; N], VaultError> {
    let mut out = [0; N];
    getrandom::fill(&mut out).map_err(|_| VaultError::Io(io::Error::other("no random numbers")))?;
    Ok(out)
}

/// Write next to the file, then move into place: a power cut leaves either the old file or the new one.
pub(crate) fn write_private(path: &Path, data: &[u8]) -> Result<(), VaultError> {
    // One at a time: two threads saving the same case would take the temporary file from each other.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let temporary = path.with_extension("new");
    let written = (|| {
        let mut file = private().create(true).truncate(true).open(&temporary)?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        replace(&temporary, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    Ok(written?)
}

/// On Windows an antivirus or a backup program may hold a fresh file for a moment.
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    let mut left = if cfg!(windows) { 20 } else { 0 };
    loop {
        match std::fs::rename(from, to) {
            Err(e) if left > 0 && e.kind() == io::ErrorKind::PermissionDenied => {
                left -= 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Ok(()) => break,
            other => return other,
        }
    }
    // Without this a power cut may undo the move itself.
    #[cfg(unix)]
    if let Some(folder) = to.parent() {
        std::fs::File::open(folder)?.sync_all()?;
    }
    Ok(())
}

/// For writing a file that only its owner can read.
pub(crate) fn private() -> std::fs::OpenOptions {
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

pub(crate) fn create_private_dir(path: &Path) -> Result<(), VaultError> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    Ok(builder.create(path)?)
}

/// On Windows the key is protected by the user account (DPAPI): a folder copied to another computer is useless.
#[cfg(windows)]
#[allow(unsafe_code)]
fn dpapi(data: &[u8], seal: bool) -> Result<Vec<u8>, VaultError> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    let size = u32::try_from(data.len()).map_err(|_| VaultError::Unreadable)?;
    let input = CRYPT_INTEGER_BLOB { cbData: size, pbData: data.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let (none, no_prompt) = (std::ptr::null(), std::ptr::null());
    // SAFETY: input points to data, which outlives the call; Windows itself fills output,
    // and we free it with LocalFree, as the function's documentation requires.
    unsafe {
        let ok = if seal {
            CryptProtectData(
                &input,
                none,
                std::ptr::null(),
                std::ptr::null(),
                no_prompt,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                no_prompt,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 || output.pbData.is_null() {
            return Err(VaultError::Unreadable);
        }
        let out = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(out)
    }
}

#[cfg(windows)]
fn protect(key: &[u8]) -> Result<Vec<u8>, VaultError> {
    dpapi(key, true)
}

#[cfg(windows)]
fn unprotect(sealed: &[u8]) -> Result<Vec<u8>, VaultError> {
    dpapi(sealed, false)
}

/// On Linux and macOS the key is in a file that only its owner can read.
#[cfg(not(windows))]
fn protect(key: &[u8]) -> Result<Vec<u8>, VaultError> {
    Ok(key.to_vec())
}

#[cfg(not(windows))]
fn unprotect(sealed: &[u8]) -> Result<Vec<u8>, VaultError> {
    Ok(sealed.to_vec())
}

/// Bytes inside a saved piece as a string of hexadecimal digits: a JSON list of numbers takes twice the space.
pub mod bytes {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(data: &[u8], to: S) -> Result<S::Ok, S::Error> {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let digit = |b: u8| char::from(DIGITS[usize::from(b)]);
        to.serialize_str(&data.iter().flat_map(|b| [digit(b >> 4), digit(b & 15)]).collect::<String>())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(from)?;
        let digit = |b: u8| char::from(b).to_digit(16).and_then(|d| u8::try_from(d).ok());
        let pairs = text.as_bytes().chunks(2);
        pairs
            .map(|p| Some(digit(p[0])? << 4 | digit(*p.get(1)?)?))
            .collect::<Option<_>>()
            .ok_or_else(|| Error::custom("damaged bytes"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Kind;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("shirma-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn case(created: u64) -> Case {
        let r =
            Replacement {
                paragraph: 0, range: 0..4, kind: Kind::Person, original: "Зуев".into(), mock: "Лось".into()
            };
        Case { created, replacements: vec![r], ..Case::new("договор.docx".into(), Lang::Ru) }
    }

    #[test]
    fn two_threads_may_save_the_same_file() {
        let dir = std::env::temp_dir().join(format!("shirma-two-{}", std::process::id()));
        create_private_dir(&dir).unwrap();
        let path = dir.join("case");
        std::thread::scope(|s| {
            for n in 0..4u8 {
                let path = &path;
                s.spawn(move || (0..40).for_each(|_| write_private(path, &[n; 3000]).unwrap()));
            }
        });
        let data = std::fs::read(&path).unwrap();
        assert!(data.len() == 3000 && data.iter().all(|b| *b == data[0]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cases_survive_a_restart_and_nothing_is_readable_on_disk() {
        let dir = folder("restart");
        let id = Vault::open(&dir).unwrap().add(&case(1), "оригинал Зуев".as_bytes()).unwrap();
        let v = Vault::open(&dir).unwrap();
        let newer = v.add(&case(2), b"x").unwrap();
        assert_eq!(v.case(&id).unwrap(), case(1));
        assert_eq!(v.get(&id, DOCUMENT).unwrap(), "оригинал Зуев".as_bytes());
        assert_eq!(v.list().unwrap().iter().map(|(i, _)| i).collect::<Vec<_>>(), [&newer, &id]);
        for name in ["case", "document"] {
            let raw = std::fs::read(dir.join("cases").join(&id).join(name)).unwrap();
            let text = String::from_utf8_lossy(&raw);
            assert!(!text.contains("Зуев") && !text.contains("договор"));
        }
        v.delete(&id).unwrap();
        assert_eq!(v.list().unwrap().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn damaged_swapped_and_foreign_files_are_refused() {
        let dir = folder("damage");
        let v = Vault::open(&dir).unwrap();
        let (a, b) = (v.add(&case(1), b"one").unwrap(), v.add(&case(2), b"two").unwrap());
        let path = |id: &str, n: &str| dir.join("cases").join(id).join(n);
        std::fs::copy(path(&a, "document"), path(&b, "document")).unwrap();
        assert!(matches!(v.get(&b, DOCUMENT), Err(VaultError::Unreadable)));
        let mut raw = std::fs::read(path(&a, "case")).unwrap();
        *raw.last_mut().unwrap() ^= 1;
        std::fs::write(path(&a, "case"), raw).unwrap();
        assert!(matches!(v.case(&a), Err(VaultError::Unreadable)));
        assert_eq!(v.list().unwrap().len(), 1, "a damaged case does not affect the others");
        assert!(v.case("../../../../etc").is_err() && v.delete("..").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn parts_are_sealed_replaced_and_dropped() {
        #[derive(Serialize, Deserialize, PartialEq, Debug)]
        struct Holder(#[serde(with = "bytes")] Vec<u8>);
        let all = Holder((0..=255).collect());
        let json = serde_json::to_string(&all).unwrap();
        assert_eq!(serde_json::from_str::<Holder>(&json).unwrap(), all);
        assert!(
            serde_json::from_str::<Holder>("\"abc\"").is_err() && serde_json::from_str::<Holder>("\"zz\"").is_err()
        );

        let dir = folder("parts");
        let v = Vault::open(&dir).unwrap();
        let unread = Case { unread: Some(Unread::default()), ..case(1) };
        let id = v.add(&unread, b"source").unwrap();
        assert!(v.get(&id, DOCUMENT).is_err());
        assert_eq!(v.get(&id, SOURCE).unwrap(), b"source");
        for text in ["Зуев", "Зуев 2"] {
            v.put(&id, "piece-1", text.as_bytes()).unwrap();
            assert_eq!(v.get(&id, "piece-1").unwrap(), text.as_bytes());
        }
        let raw = std::fs::read(dir.join("cases").join(&id).join("piece-1")).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("Зуев"));
        assert!(v.put(&id, "../x", b"x").is_err() && v.put(&id, "a.new", b"x").is_err());
        v.drop_parts(&id, |_| true).unwrap();
        assert_eq!(v.parts(&id).unwrap().len(), 1, "the case itself stays");
        assert_eq!(v.case(&id).unwrap(), unread);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn key_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = folder("mode");
        Vault::open(&dir).unwrap();
        assert_eq!(std::fs::metadata(dir.join("key")).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn data_of_earlier_versions_opens() {
        // As 0.1.2 and the first 0.2.0 wrote it: no `warned`, `allowed`, and in 0.1.2 no `seen` either.
        let old = r#"{"created":1,"title":"договор.docx","lang":"Ru","replacements":[{"paragraph":0,"range":{"start":0,"end":8},"kind":"Person","original":"Зуев","mock":"Лось"}],"spellings":["It",[{"kind":"Person","original":"Зуев","text":"Zuev","check":false}]],"review":{"findings":[[{"range":{"start":0,"end":8},"kind":"Person"}]],"doubts":[[0,{"start":9,"end":11}]],"unchecked":[{"start":0,"end":1}]},"masked":"/x/a.docx","finished":null}"#;
        let dir = folder("versions");
        let v = Vault::open(&dir).unwrap();
        for json in [old.to_string(), old.replace("\"masked\"", "\"seen\":[2],\"masked\"")] {
            let id = v.add(&case(1), b"x").unwrap();
            v.seal(&id, "case", json.as_bytes()).unwrap();
            let c = v.case(&id).unwrap();
            assert_eq!((c.replacements.len(), c.review.findings.len(), c.review.warned.len()), (1, 1, 0));
            assert_eq!(c.made, [Made { path: "/x/a.docx".into(), print: String::new() }]);
        }
        assert_eq!(v.list().unwrap().len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_interrupted_write_leaves_the_old_case_and_the_others() {
        let dir = folder("power");
        let v = Vault::open(&dir).unwrap();
        let (a, b) = (v.add(&case(1), b"one").unwrap(), v.add(&case(2), b"two").unwrap());
        std::fs::write(dir.join("cases").join(&a).join("case.new"), b"half").unwrap();
        std::fs::write(dir.join("cases").join(&b).join("case"), b"").unwrap();
        std::fs::create_dir(dir.join("cases").join("0123456789abcdef")).unwrap();
        std::fs::write(dir.join("cases").join("stray"), b"").unwrap();
        let v = Vault::open(&dir).unwrap();
        assert_eq!(v.list().unwrap(), [(a.clone(), case(1))]);
        v.update(&a, &case(3)).unwrap();
        assert_eq!(v.case(&a).unwrap(), case(3));
        // The folder is deleted while the program works.
        std::fs::remove_dir_all(dir.join("cases")).unwrap();
        assert!(v.list().unwrap().is_empty());
        v.room(10).unwrap();
        v.add(&case(4), b"x").unwrap();
        assert_eq!(v.list().unwrap().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_key_does_not_lock_the_person_out() {
        let dir = folder("key");
        Vault::open(&dir).unwrap().add(&case(1), b"x").unwrap();
        std::fs::write(dir.join("key"), b"").unwrap();
        let v = Vault::open(&dir).unwrap();
        assert!(v.renewed && v.list().unwrap().is_empty());
        v.add(&case(2), b"x").unwrap();
        let v = Vault::open(&dir).unwrap();
        assert!(!v.renewed && v.list().unwrap().len() == 1);
        let kept = std::fs::read_dir(&dir).unwrap().flatten();
        assert_eq!(kept.filter(|f| f.file_name().to_string_lossy().starts_with("key.damaged")).count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_case_that_does_not_fit_leaves_nothing_behind() {
        use std::os::unix::fs::PermissionsExt;
        let dir = folder("readonly");
        let v = Vault::open(&dir).unwrap();
        let cases = dir.join("cases");
        std::fs::set_permissions(&cases, std::fs::Permissions::from_mode(0o500)).unwrap();
        assert!(v.room(1).is_err() && v.add(&case(1), b"x").is_err());
        std::fs::set_permissions(&cases, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(std::fs::read_dir(&cases).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
