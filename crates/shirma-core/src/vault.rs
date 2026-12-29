//! «Дела»: что на что заменено. Хранятся только на этом компьютере и только зашифрованными.

use crate::hide::Replacement;
use crate::lang::Lang;
use crate::restore::Spelling;
use crate::rules::Finding;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::{self, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

const VERSION: u8 = 1;
const NONCE: usize = 24;

#[derive(Debug)]
pub enum VaultError {
    Io(io::Error),
    /// Файл повреждён или зашифрован на другом компьютере.
    Unreadable,
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "не получилось прочитать или записать файл: {}", e.kind()),
            Self::Unreadable => write!(f, "файл повреждён или создан на другом компьютере"),
        }
    }
}

impl std::error::Error for VaultError {}

impl From<io::Error> for VaultError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// Отметки, которые проверяет человек.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    pub findings: Vec<Vec<Finding>>,
    pub doubts: Vec<(usize, Range<usize>)>,
    pub unchecked: Vec<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Case {
    /// Секунды от 1970 года.
    pub created: u64,
    /// Имя исходного файла: по нему человек узнаёт документ.
    pub title: String,
    pub lang: Lang,
    pub replacements: Vec<Replacement>,
    /// Проверенные человеком написания: язык перевода и таблица.
    pub spellings: Option<(Lang, Vec<Spelling>)>,
    #[serde(default)]
    pub review: Review,
    /// Страницы, прочитанные с картинки: в них возможны ошибки в буквах и цифрах.
    #[serde(default)]
    pub seen: Vec<usize>,
    /// Файл с выдуманными данными и готовый перевод.
    #[serde(default)]
    pub masked: Option<PathBuf>,
    #[serde(default)]
    pub finished: Option<PathBuf>,
}

pub struct Vault {
    dir: PathBuf,
    cipher: XChaCha20Poly1305,
}

impl Vault {
    pub fn open(dir: &Path) -> Result<Self, VaultError> {
        create_private_dir(dir)?;
        create_private_dir(&dir.join("cases"))?;
        let path = dir.join("key");
        let key = match std::fs::read(&path) {
            Ok(sealed) => unprotect(&sealed)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let key = random::<32>()?;
                write_private(&path, &protect(&key)?)?;
                key.to_vec()
            }
            Err(e) => return Err(e.into()),
        };
        let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|_| VaultError::Unreadable)?;
        Ok(Self { dir: dir.to_path_buf(), cipher })
    }

    /// Сохраняет дело вместе с оригиналом. Возвращает номер дела.
    pub fn add(&self, case: &Case, original: &[u8]) -> Result<String, VaultError> {
        let id: String = random::<8>()?.iter().map(|b| format!("{b:02x}")).collect();
        create_private_dir(&self.folder(&id)?)?;
        self.seal(&id, "document", original)?;
        self.update(&id, case)?;
        Ok(id)
    }

    pub fn update(&self, id: &str, case: &Case) -> Result<(), VaultError> {
        let json = serde_json::to_vec(case).map_err(|_| VaultError::Unreadable)?;
        self.seal(id, "case", &json)
    }

    pub fn case(&self, id: &str) -> Result<Case, VaultError> {
        serde_json::from_slice(&self.open_sealed(id, "case")?).map_err(|_| VaultError::Unreadable)
    }

    pub fn document(&self, id: &str) -> Result<Vec<u8>, VaultError> {
        self.open_sealed(id, "document")
    }

    /// Все читаемые дела, новые впереди. Повреждённое дело не мешает остальным.
    pub fn list(&self) -> Result<Vec<(String, Case)>, VaultError> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(self.dir.join("cases"))? {
            let id = entry?.file_name().to_string_lossy().into_owned();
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
        // Номер приходит из окна программы: пути вроде «../» не пропускаем.
        if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(VaultError::Unreadable);
        }
        Ok(self.dir.join("cases").join(id))
    }

    fn seal(&self, id: &str, name: &str, data: &[u8]) -> Result<(), VaultError> {
        let nonce = random::<NONCE>()?;
        // Номер дела и вид файла входят в подпись: файлы нельзя подменить друг другом.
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
    getrandom::fill(&mut out).map_err(|_| VaultError::Io(io::Error::other("нет случайных чисел")))?;
    Ok(out)
}

/// Сначала рядом, потом на место: при выключении света останется либо старый файл, либо новый.
fn write_private(path: &Path, data: &[u8]) -> Result<(), VaultError> {
    let temporary = path.with_extension("new");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temporary)?;
    file.write_all(data)?;
    file.sync_all()?;
    drop(file);
    Ok(std::fs::rename(&temporary, path)?)
}

fn create_private_dir(path: &Path) -> Result<(), VaultError> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    Ok(builder.create(path)?)
}

/// В Windows ключ защищён учётной записью (DPAPI): скопированная папка на другом компьютере бесполезна.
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
    // SAFETY: input указывает на data, живущий до конца вызова; output заполняет сама Windows,
    // и мы освобождаем его через LocalFree, как требует описание функции.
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

/// В Linux и macOS ключ лежит в файле, который может читать только владелец.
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
            seen: vec![],
            spellings: None,
            review: Review::default(),
            masked: None,
            finished: None,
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
        assert_eq!(v.list().unwrap().len(), 1, "повреждённое дело не мешает остальным");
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
}
