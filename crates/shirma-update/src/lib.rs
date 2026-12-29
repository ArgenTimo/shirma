//! One-click update: the release description, signature check, installer download.
//!
//! The release description is signed, and it holds the installer's checksum. So neither the site nor the network
//! can slip in another program: that takes the private key, which is not there.
#![deny(unsafe_code)]

use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateError {
    /// No connection or no release.
    Network,
    /// The signature, checksum or description does not match.
    Untrusted,
    Disk,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    file: String,
    size: u64,
    sha256: String,
}

const MAX_ABOUT: u64 = 64 * 1024;
const MAX_INSTALLER: u64 = 1 << 30;
/// The signature applies only to Shirma releases: it will not fit anywhere else.
const PURPOSE: &[u8] = b"shirma release v1\n";

pub fn signed_bytes(about: &[u8]) -> Vec<u8> {
    [PURPOSE, about].concat()
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    let t = text.trim();
    if t.len() % 2 != 0 || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..t.len()).step_by(2).map(|i| u8::from_str_radix(&t[i..i + 2], 16).ok()).collect()
}

/// "1.10.0" is newer than "1.9.3". An unfamiliar version format is not accepted at all.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// Checks the signature and reads the description. `None`: the release is not newer than ours.
pub fn read(about: &[u8], signature: &str, key: &str, current: &str) -> Result<Option<Release>, UpdateError> {
    let bad = UpdateError::Untrusted;
    let key: [u8; 32] = unhex(key).ok_or(bad)?.try_into().map_err(|_| bad)?;
    let key = VerifyingKey::from_bytes(&key).map_err(|_| bad)?;
    let signature: [u8; 64] = unhex(signature).ok_or(bad)?.try_into().map_err(|_| bad)?;
    key.verify_strict(&signed_bytes(about), &Signature::from_bytes(&signature)).map_err(|_| bad)?;
    let v: serde_json::Value = serde_json::from_slice(about).map_err(|_| bad)?;
    let text = |k: &str| v[k].as_str().map(str::to_string).ok_or(bad);
    let release = Release {
        version: text("version")?,
        notes: text("notes")?,
        file: text("file")?,
        size: v["size"].as_u64().ok_or(bad)?,
        sha256: text("sha256")?,
    };
    // The file name goes into a URL and onto the disk, so it has only letters, digits, dots and hyphens.
    let plain = release.file.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
    if !plain || !release.file.ends_with(".exe") || release.size > MAX_INSTALLER {
        return Err(bad);
    }
    let (new, old) = (numbers(&release.version).ok_or(bad)?, numbers(current).ok_or(bad)?);
    Ok((new > old).then_some(release))
}

fn agent(secure: bool) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(secure)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_global(Some(Duration::from_secs(1800)))
        .user_agent("shirma")
        .build()
        .into()
}

pub struct Updates {
    /// The release folder without a trailing slash.
    pub address: String,
    pub key: String,
    pub current: String,
}

impl Updates {
    fn get(&self, name: &str) -> Result<impl Read + use<>, UpdateError> {
        // Without https only on this computer, for testing.
        let local = self.address.starts_with("http://127.0.0.1:");
        let answer = agent(!local).get(format!("{}/{name}", self.address)).call().map_err(|_| UpdateError::Network)?;
        Ok(answer.into_body().into_reader())
    }

    fn small(&self, name: &str) -> Result<Vec<u8>, UpdateError> {
        let mut out = Vec::new();
        self.get(name)?.take(MAX_ABOUT).read_to_end(&mut out).map_err(|_| UpdateError::Network)?;
        Ok(out)
    }

    pub fn check(&self) -> Result<Option<Release>, UpdateError> {
        let about = self.small("latest.json")?;
        let signature = String::from_utf8(self.small("latest.json.sig")?).map_err(|_| UpdateError::Untrusted)?;
        read(&about, &signature, &self.key, &self.current)
    }

    /// Downloads the installer. A file with an executable name appears only after the checksum is verified.
    pub fn download(
        &self,
        release: &Release,
        folder: &Path,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<PathBuf, UpdateError> {
        let disk = |_| UpdateError::Disk;
        // Earlier installers are no longer needed.
        let _ = std::fs::remove_dir_all(folder);
        std::fs::create_dir_all(folder).map_err(disk)?;
        let part = folder.join("update.part");
        let mut file = std::fs::File::create_new(&part).map_err(disk)?;
        let mut from = self.get(&release.file)?.take(release.size + 1);
        let (mut sum, mut done, mut buffer) = (Sha256::new(), 0u64, vec![0u8; 1 << 16]);
        loop {
            let n = from.read(&mut buffer).map_err(|_| UpdateError::Network)?;
            if n == 0 {
                break;
            }
            sum.update(&buffer[..n]);
            file.write_all(&buffer[..n]).map_err(disk)?;
            done += n as u64;
            progress(done, release.size);
        }
        file.sync_all().map_err(disk)?;
        drop(file);
        if done != release.size {
            let _ = std::fs::remove_file(&part);
            return Err(if done < release.size { UpdateError::Network } else { UpdateError::Untrusted });
        }
        if hex(&sum.finalize()) != release.sha256.to_lowercase() {
            let _ = std::fs::remove_file(&part);
            return Err(UpdateError::Untrusted);
        }
        let path = folder.join(&release.file);
        std::fs::rename(&part, &path).map_err(disk)?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use std::io::{BufRead, BufReader};

    fn about(version: &str, file: &str, data: &[u8]) -> Vec<u8> {
        serde_json::json!({"version": version, "notes": "Faster", "file": file, "size": data.len(), "sha256": hex(&Sha256::digest(data))})
            .to_string()
            .into_bytes()
    }

    fn sign(about: &[u8]) -> (String, String) {
        let key = SigningKey::from_bytes(&[7; 32]);
        (hex(&key.sign(&signed_bytes(about)).to_bytes()), hex(key.verifying_key().as_bytes()))
    }

    #[test]
    fn only_a_signed_newer_release_is_accepted() {
        let a = about("0.10.0", "S.exe", b"new");
        let (s, k) = sign(&a);
        assert_eq!(read(&a, &s, &k, "0.9.9").unwrap().unwrap().version, "0.10.0");
        assert_eq!(read(&a, &s, &k, "0.10.0"), Ok(None));
        assert_eq!(read(&a, &s, &k, "1.0.0"), Ok(None), "never roll back to an old version");
        let changed = String::from_utf8(a.clone()).unwrap().replace("0.10.0", "0.11.0");
        assert_eq!(read(changed.as_bytes(), &s, &k, "0.9.9"), Err(UpdateError::Untrusted));
        let other = hex(SigningKey::from_bytes(&[8; 32]).verifying_key().as_bytes());
        assert_eq!(read(&a, &s, &other, "0.9.9"), Err(UpdateError::Untrusted));
        assert_eq!(read(&a, "", &k, "0.9.9"), Err(UpdateError::Untrusted));
        for file in ["../S.exe", "a/b.exe", "S.bat", "C:S.exe", ""] {
            let a = about("0.10.0", file, b"new");
            let (s, k) = sign(&a);
            assert_eq!(read(&a, &s, &k, "0.9.9"), Err(UpdateError::Untrusted), "{file}");
        }
    }

    /// A small site on this computer.
    fn site(files: Vec<(&'static str, Vec<u8>)>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap() > 2 {
                    line.clear();
                }
                let name = first.split(' ').nth(1).unwrap().trim_start_matches('/').to_string();
                let (code, body) = files
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map_or(("404 Not Found", vec![]), |(_, d)| ("200 OK", d.clone()));
                let head = format!("HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        address
    }

    #[test]
    fn download_checks_every_byte() {
        let good = vec![5u8; 200_000];
        let a = about("0.2.0", "S.exe", &good);
        let (s, key) = sign(&a);
        let mut bad = good.clone();
        bad[100_000] = 6;
        let longer = [good.clone(), vec![1]].concat();
        let folder = std::env::temp_dir().join(format!("shirma-update-{}", std::process::id()));
        for (body, want) in [
            (good.clone(), Ok(())),
            (bad, Err(UpdateError::Untrusted)),
            (longer, Err(UpdateError::Untrusted)),
            (good[..1000].to_vec(), Err(UpdateError::Network)),
        ] {
            let address =
                site(vec![("latest.json", a.clone()), ("latest.json.sig", s.clone().into_bytes()), ("S.exe", body)]);
            let updates = Updates { address, key: key.clone(), current: "0.1.0".into() };
            let release = updates.check().unwrap().unwrap();
            let mut last = 0;
            let got = updates.download(&release, &folder, |done, _| last = done);
            assert_eq!(got.as_ref().map(|_| ()).map_err(|e| *e), want);
            assert_eq!(std::fs::read_dir(&folder).unwrap().count(), usize::from(want.is_ok()));
            if let Ok(path) = got {
                assert_eq!(std::fs::read(path).unwrap(), good);
                assert_eq!(last, 200_000);
            }
        }
        std::fs::remove_dir_all(folder).unwrap();
        let nowhere = Updates { address: site(vec![]), key: key.clone(), current: "0.1.0".into() };
        assert_eq!(nowhere.check(), Err(UpdateError::Network));
        let open = Updates { address: "http://example.invalid".into(), key, current: "0.1.0".into() };
        assert_eq!(open.check(), Err(UpdateError::Network), "never connect without https");
    }
}
