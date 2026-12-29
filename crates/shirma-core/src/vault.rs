//! Cases: what was replaced with what. Stored only on this computer and only encrypted.

use crate::hide::Replacement;
use crate::lang::Lang;
use crate::restore::Spelling;
use crate::rules::Finding;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;
use std::io::{self, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

const VERSION: u8 = 1;
const NONCE: usize = 24;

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
    /// How the original was read when the marks were made. Empty in cases of earlier versions.
    #[serde(default)]
    pub reading: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Made {
    pub path: PathBuf,
    /// Shows whether somebody has changed the file since then. Empty in cases of earlier versions.
    pub print: String,
}

impl Case {
    /// Puts the current replacements aside; `new` takes their place.
    pub fn replace(&mut self, new: Vec<Replacement>) {
        let old = std::mem::replace(&mut self.replacements, new);
        self.earlier.retain(|e| *e != self.replacements && *e != old);
        if !old.is_empty() && old != self.replacements {
            self.earlier.push(old);
        }
    }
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
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                std::fs::rename(&path, dir.join(format!("key.damaged-{now}")))?;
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
        if let Err(e) = self.seal(&id, "document", original).and_then(|()| self.update(&id, case)) {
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
        write_private(&path, &vec![0; size + 65_536])?;
        Ok(std::fs::remove_file(path)?)
    }

    pub fn update(&self, id: &str, case: &Case) -> Result<(), VaultError> {
        let json = serde_json::to_vec(case).map_err(|_| VaultError::Unreadable)?;
        self.seal(id, "case", &json)
    }

    pub fn case(&self, id: &str) -> Result<Case, VaultError> {
        let mut case: Case =
            serde_json::from_slice(&self.open_sealed(id, "case")?).map_err(|_| VaultError::Unreadable)?;
        if !case.tracked {
            for path in [&case.masked, &case.finished].into_iter().flatten() {
                if case.made.iter().all(|m| m.path != *path) {
                    case.made.push(Made { path: path.clone(), print: String::new() });
                }
            }
        }
        Ok(case)
    }

    pub fn document(&self, id: &str) -> Result<Vec<u8>, VaultError> {
        self.open_sealed(id, "document")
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
fn write_private(path: &Path, data: &[u8]) -> Result<(), VaultError> {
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
        Case {
            created,
            title: "договор.docx".into(),
            lang: Lang::Ru,
            replacements: vec![r],
            earlier: vec![],
            seen: vec![],
            spellings: None,
            review: Review::default(),
            masked: None,
            finished: None,
            made: vec![],
            tracked: true,
            reading: String::new(),
        }
    }

    #[test]
    fn cases_survive_a_restart_and_nothing_is_readable_on_disk() {
        let dir = folder("restart");
        let id = Vault::open(&dir).unwrap().add(&case(1), "оригинал Зуев".as_bytes()).unwrap();
        let v = Vault::open(&dir).unwrap();
        let newer = v.add(&case(2), b"x").unwrap();
        assert_eq!(v.case(&id).unwrap(), case(1));
        assert_eq!(v.document(&id).unwrap(), "оригинал Зуев".as_bytes());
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
        assert!(matches!(v.document(&b), Err(VaultError::Unreadable)));
        let mut raw = std::fs::read(path(&a, "case")).unwrap();
        *raw.last_mut().unwrap() ^= 1;
        std::fs::write(path(&a, "case"), raw).unwrap();
        assert!(matches!(v.case(&a), Err(VaultError::Unreadable)));
        assert_eq!(v.list().unwrap().len(), 1, "a damaged case does not affect the others");
        assert!(v.case("../../../../etc").is_err() && v.delete("..").is_err());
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
