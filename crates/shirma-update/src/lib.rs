//! One-click update: the release description, signature check, installer download.
//!
//! The release description is signed, and it holds the installer's checksum. So neither the site nor the network
//! can slip in another program: that takes the private key, which is not there.
#![deny(unsafe_code)]

use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateError {
    /// No connection or no release.
    Network,
    /// The signature, checksum or description does not match.
    Untrusted,
    Disk,
    /// The person has stopped the download. What is here stays for the next time.
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    file: String,
    size: u64,
    sha256: String,
    /// The signed description itself: it is kept next to the installer, see `unfinished`.
    about: Vec<u8>,
    signature: String,
}

const MAX_ABOUT: u64 = 64 * 1024;
const MAX_INSTALLER: u64 = 1 << 30;
/// A connection is given up only when nothing at all arrives for this long. The whole download has no time limit.
const STALL: Duration = Duration::from_millis(if cfg!(test) { 2_000 } else { 20_000 });
/// How many times in a row a download may fail to move forward before the person is told.
/// Each next pause is longer: about five minutes in all, enough to restart a router or to change the network.
const TRIES: u32 = if cfg!(test) { 3 } else { 30 };
/// The site answers, but not with the file: waiting helps little.
const WRONG: u32 = TRIES / 3;
const LONGEST: u32 = 5;
const PAUSE: Duration = Duration::from_millis(if cfg!(test) { 10 } else { 2_000 });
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
    let release = trusted(about, signature, key)?;
    let bad = UpdateError::Untrusted;
    let (new, old) = (numbers(&release.version).ok_or(bad)?, numbers(current).ok_or(bad)?);
    Ok((new > old).then_some(release))
}

fn trusted(about: &[u8], signature: &str, key: &str) -> Result<Release, UpdateError> {
    let bad = UpdateError::Untrusted;
    let key: [u8; 32] = unhex(key).ok_or(bad)?.try_into().map_err(|_| bad)?;
    let key = VerifyingKey::from_bytes(&key).map_err(|_| bad)?;
    let bytes: [u8; 64] = unhex(signature).ok_or(bad)?.try_into().map_err(|_| bad)?;
    key.verify_strict(&signed_bytes(about), &Signature::from_bytes(&bytes)).map_err(|_| bad)?;
    let v: serde_json::Value = serde_json::from_slice(about).map_err(|_| bad)?;
    let text = |k: &str| v[k].as_str().map(str::to_string).ok_or(bad);
    let release = Release {
        version: text("version")?,
        notes: text("notes")?,
        file: text("file")?,
        size: v["size"].as_u64().ok_or(bad)?,
        sha256: text("sha256")?.to_lowercase(),
        about: about.to_vec(),
        signature: signature.to_string(),
    };
    // Both names go onto the disk, the file name also into a URL: only letters, digits, dots and hyphens.
    let plain = release.file.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
    let sum = unhex(&release.sha256).is_some_and(|s| s.len() == 32);
    if !plain || !sum || !release.file.ends_with(".exe") || release.size > MAX_INSTALLER {
        return Err(bad);
    }
    Ok(release)
}

/// Whether the file on the disk, not what came from the network, is exactly the signed one.
fn intact(path: &Path, release: &Release) -> bool {
    let sum = || -> std::io::Result<String> {
        let (mut file, mut sum, mut buffer) = (std::fs::File::open(path)?, Sha256::new(), vec![0u8; 1 << 16]);
        loop {
            match file.read(&mut buffer)? {
                0 => return Ok(hex(&sum.finalize())),
                n => sum.update(&buffer[..n]),
            }
        }
    };
    length(path) == release.size && sum().is_ok_and(|s| s == release.sha256)
}

fn length(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

fn agent(secure: bool) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(secure)
        // The certificates the computer itself trusts: antivirus programs and offices look into https with their
        // own. What is installed depends on our signature, not on them.
        .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(STALL))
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
    /// Asks for a file, from the given byte on if some of it is already here.
    fn get(&self, name: &str, from: u64) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
        // Without https only on this computer, for testing.
        let local = self.address.starts_with("http://127.0.0.1:");
        let mut ask = agent(!local).get(format!("{}/{name}", self.address));
        if from > 0 {
            ask = ask.header("Range", format!("bytes={from}-"));
        }
        ask.call()
    }

    fn small(&self, name: &str) -> Result<Vec<u8>, UpdateError> {
        let network = |_| UpdateError::Network;
        let answer = self.get(name, 0).map_err(network)?;
        let mut out = Vec::new();
        answer.into_body().into_reader().take(MAX_ABOUT).read_to_end(&mut out).map_err(|_| UpdateError::Network)?;
        // A web page instead of the file: the sign-in page of a hotel or cafe network.
        if out.trim_ascii_start().starts_with(b"<") {
            return Err(UpdateError::Network);
        }
        Ok(out)
    }

    pub fn check(&self) -> Result<Option<Release>, UpdateError> {
        let look = || {
            let about = self.small("latest.json")?;
            let signature = String::from_utf8(self.small("latest.json.sig")?).map_err(|_| UpdateError::Untrusted)?;
            read(&about, &signature, &self.key, &self.current)
        };
        // A release published between the two requests gives a signature from another description: look again.
        look().or_else(|e| if e == UpdateError::Untrusted { look() } else { Err(e) })
    }

    /// Downloads the installer. A file with an executable name appears only after the checksum is verified.
    /// A broken download goes on from where it stopped, also after a restart of the program.
    /// `progress` gets the bytes here and in all; it is also asked while the network is away. `false` stops.
    pub fn download(
        &self,
        release: &Release,
        folder: &Path,
        mut progress: impl FnMut(u64, u64) -> bool,
    ) -> Result<PathBuf, UpdateError> {
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let disk = |_| UpdateError::Disk;
        std::fs::create_dir_all(folder).map_err(disk)?;
        let path = folder.join(&release.file);
        // The name holds the checksum: parts of different installers never mix.
        let part = folder.join(format!("{}.part", release.sha256));
        // Earlier installers are no longer needed.
        for old in std::fs::read_dir(folder).map_err(disk)?.flatten().map(|e| e.path()) {
            if old != path && old != part {
                let _ = std::fs::remove_file(old);
            }
        }
        let ready = intact(&path, release);
        if ready {
            progress(release.size, release.size);
        } else {
            let _ = std::fs::remove_file(&path);
            let resumed = length(&part) > 0;
            self.fetch(release, &part, &mut progress)?;
            if resumed && !intact(&part, release) {
                // The old beginning may be damaged: once more from zero.
                std::fs::remove_file(&part).map_err(disk)?;
                self.fetch(release, &part, &mut progress)?;
            }
            if !intact(&part, release) {
                let _ = std::fs::remove_file(&part);
                return Err(UpdateError::Untrusted);
            }
        }
        std::fs::write(folder.join("latest.json"), &release.about).map_err(disk)?;
        std::fs::write(folder.join("latest.json.sig"), &release.signature).map_err(disk)?;
        if !ready {
            std::fs::rename(&part, &path).map_err(disk)?;
        }
        Ok(path)
    }

    /// Brings all bytes, over as many connections as it takes, while each few attempts move it forward.
    fn fetch(
        &self,
        release: &Release,
        part: &Path,
        progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Result<(), UpdateError> {
        let (mut best, mut idle) = (length(part), 0);
        loop {
            match self.connect(release, part, &mut idle, progress) {
                Err(UpdateError::Network) => {}
                Err(UpdateError::Stopped) => return Err(UpdateError::Stopped),
                Err(e) => {
                    // Not our file, or no room: do not keep the space taken.
                    let _ = std::fs::remove_file(part);
                    return Err(e);
                }
                Ok(()) => return Ok(()),
            }
            let now = length(part);
            idle = if now > best { 0 } else { idle + 1 };
            best = best.max(now);
            if idle >= TRIES {
                return Err(UpdateError::Network);
            }
            // In short steps: the person may press the button meanwhile.
            for _ in 0..idle.clamp(1, LONGEST) {
                std::thread::sleep(PAUSE);
                if !progress(now.min(release.size), release.size) {
                    return Err(UpdateError::Stopped);
                }
            }
        }
    }

    /// One connection: adds to the part what the site gives.
    fn connect(
        &self,
        release: &Release,
        part: &Path,
        idle: &mut u32,
        progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Result<(), UpdateError> {
        let disk = |_| UpdateError::Disk;
        let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(part).map_err(disk)?;
        let mut done = file.seek(SeekFrom::End(0)).map_err(disk)?;
        if done > release.size {
            file.set_len(0).map_err(disk)?;
            done = file.seek(SeekFrom::Start(0)).map_err(disk)?;
        }
        if done == release.size {
            return Ok(());
        }
        let answer = match self.get(&release.file, done) {
            Ok(answer) => answer,
            Err(e) => {
                match e {
                    ureq::Error::StatusCode(416) => file.set_len(0).map_err(disk)?,
                    ureq::Error::StatusCode(_) => *idle += WRONG,
                    _ => {}
                }
                return Err(UpdateError::Network);
            }
        };
        let goes_on = answer.status().as_u16() == 206;
        let rest = if goes_on { release.size - done } else { release.size };
        // A web page or a cut answer must not replace the bytes that are already here.
        let page = answer.headers().get("content-type").is_some_and(|t| t.as_bytes().starts_with(b"text/html"));
        if page || answer.body().content_length().is_some_and(|l| l < rest) {
            *idle += WRONG;
            return Err(UpdateError::Network);
        }
        if !goes_on {
            file.set_len(0).map_err(disk)?;
            done = file.seek(SeekFrom::Start(0)).map_err(disk)?;
        }
        let mut from = answer.into_body().into_reader().take(rest + 1);
        let mut buffer = vec![0u8; 1 << 16];
        let mut go = progress(done, release.size);
        while done <= release.size {
            let n = match from.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(_) => {
                    file.sync_all().map_err(disk)?;
                    return Err(UpdateError::Network);
                }
            };
            file.write_all(&buffer[..n]).map_err(disk)?;
            done += n as u64;
            go = progress(done.min(release.size), release.size);
            if !go {
                break;
            }
        }
        file.sync_all().map_err(disk)?;
        if !go && done < release.size {
            return Err(UpdateError::Stopped);
        }
        match done.cmp(&release.size) {
            std::cmp::Ordering::Less => Err(UpdateError::Network),
            std::cmp::Ordering::Equal => Ok(()),
            std::cmp::Ordering::Greater => Err(UpdateError::Untrusted),
        }
    }

    /// The way back after an installation that was cut short: the installer kept from the last update, verified
    /// again by its signature. For a program that starts and finds its own files missing. Never an older version.
    pub fn unfinished(&self, folder: &Path) -> Option<PathBuf> {
        let about = std::fs::read(folder.join("latest.json")).ok()?;
        let signature = std::fs::read_to_string(folder.join("latest.json.sig")).ok()?;
        let release = trusted(&about, &signature, &self.key).ok()?;
        let path = folder.join(&release.file);
        (numbers(&release.version)? >= numbers(&self.current)? && intact(&path, &release)).then_some(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use std::io::{BufRead, BufReader};
    use std::net::TcpStream;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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

    /// A small site on this computer. The answer gets the file name, the first byte asked for and the connection.
    fn serve(answer: impl Fn(&str, usize, &mut TcpStream) + Send + Sync + 'static) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let answer = Arc::new(answer);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let (mut stream, answer) = (stream.unwrap(), answer.clone());
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut first = String::new();
                    reader.read_line(&mut first).unwrap();
                    let (mut line, mut from) = (String::new(), 0);
                    while reader.read_line(&mut line).unwrap() > 2 {
                        if let Some(range) = line.to_lowercase().strip_prefix("range: bytes=") {
                            from = range.trim().trim_end_matches('-').parse().unwrap();
                        }
                        line.clear();
                    }
                    answer(first.split(' ').nth(1).unwrap().trim_start_matches('/'), from, &mut stream);
                });
            }
        });
        address
    }

    fn head(to: &mut TcpStream, code: &str, more: &str, length: usize) {
        let _ = write!(to, "HTTP/1.1 {code}\r\n{more}Content-Length: {length}\r\nConnection: close\r\n\r\n");
    }

    /// The description, its signature and the installer, all as they should be.
    fn honest(to: &mut TcpStream, name: &str, from: usize, a: &[u8], s: &str, data: &[u8]) {
        let body = match name {
            "latest.json" => a,
            "latest.json.sig" => s.as_bytes(),
            "S.exe" => data,
            _ => return head(to, "404 Not Found", "", 0),
        };
        head(to, if from > 0 { "206 Partial Content" } else { "200 OK" }, "", body.len() - from);
        let _ = to.write_all(&body[from..]);
    }

    fn site(files: Vec<(&'static str, Vec<u8>)>) -> String {
        serve(move |name, _, to| match files.iter().find(|(n, _)| *n == name) {
            Some((_, body)) => {
                head(to, "200 OK", "", body.len());
                let _ = to.write_all(body);
            }
            None => head(to, "404 Not Found", "", 0),
        })
    }

    struct Folder(PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn folder(name: &str) -> Folder {
        let f = std::env::temp_dir().join(format!("shirma-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&f);
        Folder(f)
    }

    fn data() -> Vec<u8> {
        (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect()
    }

    /// Release 0.2.0 on a site whose installer is given out by `exe`.
    fn release(exe: impl Fn(usize, &mut TcpStream) + Send + Sync + 'static) -> (Updates, Release) {
        let a = about("0.2.0", "S.exe", &data());
        let (s, key) = sign(&a);
        let address = serve(move |name, from, to| match name {
            "S.exe" => exe(from, to),
            _ => honest(to, name, from, &a, &s, &[]),
        });
        let updates = Updates { address, key, current: "0.1.0".into() };
        let release = updates.check().unwrap().unwrap();
        (updates, release)
    }

    fn files(folder: &Folder) -> Vec<String> {
        let mut names: Vec<String> =
            std::fs::read_dir(&folder.0).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn download_checks_every_byte() {
        let good = data();
        let a = about("0.2.0", "S.exe", &good);
        let (s, key) = sign(&a);
        let mut bad = good.clone();
        bad[100_000] ^= 1;
        let longer = [good.clone(), vec![1]].concat();
        for (body, want) in [
            (good.clone(), Ok(())),
            (bad, Err(UpdateError::Untrusted)),
            (longer, Err(UpdateError::Untrusted)),
            (good[..1000].to_vec(), Err(UpdateError::Network)),
        ] {
            let folder = folder("bytes");
            let address =
                site(vec![("latest.json", a.clone()), ("latest.json.sig", s.clone().into_bytes()), ("S.exe", body)]);
            let updates = Updates { address, key: key.clone(), current: "0.1.0".into() };
            let release = updates.check().unwrap().unwrap();
            let mut last = 0;
            let got = updates.download(&release, &folder.0, |done, _| {
                last = done;
                true
            });
            assert_eq!(got.as_ref().map(|_| ()).map_err(|e| *e), want);
            assert_eq!(files(&folder).iter().any(|f| f.ends_with(".exe")), want.is_ok());
            if let Ok(path) = got {
                assert_eq!(std::fs::read(path).unwrap(), good);
                assert_eq!(last, 300_000);
            }
        }
        let nowhere = Updates { address: site(vec![]), key: key.clone(), current: "0.1.0".into() };
        assert_eq!(nowhere.check(), Err(UpdateError::Network));
        let closed = Updates { address: "http://127.0.0.1:1".into(), key: key.clone(), current: "0.1.0".into() };
        assert_eq!(closed.check(), Err(UpdateError::Network));
        let open = Updates { address: "http://example.invalid".into(), key, current: "0.1.0".into() };
        assert_eq!(open.check(), Err(UpdateError::Network), "never connect without https");
    }

    #[test]
    fn a_slow_download_ends_well_and_shows_progress() {
        // Three times longer than the stall limit in all, but something keeps coming.
        let (updates, release) = release(|_, to| {
            head(to, "200 OK", "", 300_000);
            for piece in data().chunks(30_000) {
                let _ = to.write_all(piece);
                std::thread::sleep(STALL / 3);
            }
        });
        let (folder, mut seen) = (folder("slow"), vec![]);
        updates
            .download(&release, &folder.0, |done, all| {
                seen.push((done, all));
                true
            })
            .unwrap();
        assert!(seen.len() >= 10 && seen.is_sorted() && seen.iter().all(|s| s.1 == 300_000), "{seen:?}");
    }

    #[test]
    fn a_connection_that_keeps_breaking_or_stalling_goes_on_from_where_it_stopped() {
        let asked = Arc::new(Mutex::new(vec![]));
        let log = asked.clone();
        let (updates, release) = release(move |from, to| {
            log.lock().unwrap().push(from);
            head(to, if from > 0 { "206 Partial Content" } else { "200 OK" }, "", 300_000 - from);
            let _ = to.write_all(&data()[from..(from + 50_000).min(300_000)]);
            if from == 50_000 {
                std::thread::sleep(STALL * 2);
            }
        });
        let folder = folder("breaks");
        let path = updates.download(&release, &folder.0, |_, _| true).unwrap();
        assert_eq!(std::fs::read(path).unwrap(), data());
        assert_eq!(*asked.lock().unwrap(), [0, 50_000, 100_000, 150_000, 200_000, 250_000]);
    }

    #[test]
    fn a_second_attempt_continues_or_starts_clean() {
        let up = Arc::new(AtomicBool::new(false));
        let ready = up.clone();
        // First the network is lost at 40 000, then a sign-in page answers, then all is well.
        let (updates, release) = release(move |from, to| {
            if ready.load(Ordering::Relaxed) {
                honest(to, "S.exe", from, &[], "", &data());
            } else if from == 0 {
                head(to, "200 OK", "", 300_000);
                let _ = to.write_all(&data()[..40_000]);
            } else {
                head(to, "200 OK", "Content-Type: text/html\r\n", 400_000);
                let _ = to.write_all(&[b'<'; 400_000]);
            }
        });
        let folder = folder("second");
        assert_eq!(updates.download(&release, &folder.0, |_, _| true), Err(UpdateError::Network));
        let part = folder.0.join(&files(&folder)[0]);
        assert_eq!(std::fs::read(&part).unwrap(), data()[..40_000]);
        up.store(true, Ordering::Relaxed);
        let mut first = None;
        let path = updates
            .download(&release, &folder.0, |done, _| {
                first.get_or_insert(done);
                true
            })
            .unwrap();
        assert_eq!((first, std::fs::read(&path).unwrap()), (Some(40_000), data()));

        // A leftover that is damaged, complete but damaged, or too long does not get in the way.
        for leftover in [vec![9; 40_000], vec![9; 300_000], vec![9; 300_001]] {
            std::fs::remove_file(&path).unwrap();
            std::fs::write(&part, leftover).unwrap();
            std::fs::write(folder.0.join("Old.exe"), "old").unwrap();
            updates.download(&release, &folder.0, |_, _| true).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), data());
            assert_eq!(files(&folder), ["S.exe", "latest.json", "latest.json.sig"]);
        }
    }

    #[test]
    fn a_stopped_download_keeps_its_part_and_goes_on() {
        let away = Arc::new(AtomicBool::new(false));
        let lost = away.clone();
        let (updates, release) = release(move |from, to| {
            if !lost.load(Ordering::Relaxed) {
                honest(to, "S.exe", from, &[], "", &data());
            }
        });
        let folder = folder("stopped");
        assert_eq!(updates.download(&release, &folder.0, |done, _| done < 100_000), Err(UpdateError::Stopped));
        let kept = length(&folder.0.join(&files(&folder)[0]));
        assert!((100_000..300_000).contains(&kept));
        // The button works also while there is no network.
        away.store(true, Ordering::Relaxed);
        let mut asked = 0;
        let stop = |done, _| {
            asked += 1;
            done == kept && asked < 2
        };
        assert_eq!(updates.download(&release, &folder.0, stop), Err(UpdateError::Stopped));
        away.store(false, Ordering::Relaxed);
        let mut first = None;
        let path = updates.download(&release, &folder.0, |done, _| {
            first.get_or_insert(done);
            true
        });
        assert_eq!((first, std::fs::read(path.unwrap()).unwrap()), (Some(kept), data()));
    }

    #[test]
    fn a_ready_installer_is_verified_again_and_not_downloaded_twice() {
        let count = Arc::new(AtomicUsize::new(0));
        let n = count.clone();
        let (updates, release) = release(move |from, to| {
            n.fetch_add(1, Ordering::Relaxed);
            honest(to, "S.exe", from, &[], "", &data());
        });
        let folder = folder("ready");
        // Two presses at once.
        std::thread::scope(|s| {
            let both = [(); 2].map(|()| s.spawn(|| updates.download(&release, &folder.0, |_, _| true).unwrap()));
            for press in both {
                assert_eq!(std::fs::read(press.join().unwrap()).unwrap(), data());
            }
        });
        assert_eq!(count.load(Ordering::Relaxed), 1);
        // Replaced in the meantime.
        std::fs::write(folder.0.join("S.exe"), vec![1; 300_000]).unwrap();
        let path = updates.download(&release, &folder.0, |_, _| true).unwrap();
        assert_eq!(std::fs::read(path).unwrap(), data());
        assert_eq!(count.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn an_interrupted_installation_finds_its_verified_installer() {
        let (updates, release) = release(|from, to| honest(to, "S.exe", from, &[], "", &data()));
        let folder = folder("unfinished");
        assert_eq!(updates.unfinished(&folder.0), None);
        let path = updates.download(&release, &folder.0, |_, _| true).unwrap();
        assert_eq!(updates.unfinished(&folder.0), Some(path.clone()));
        let at = |current: &str| Updates { address: String::new(), key: updates.key.clone(), current: current.into() };
        assert_eq!(at("0.2.0").unfinished(&folder.0), Some(path.clone()), "the program file may be new already");
        assert_eq!(at("0.3.0").unfinished(&folder.0), None, "never roll back");
        std::fs::write(path, vec![1; 300_000]).unwrap();
        assert_eq!(updates.unfinished(&folder.0), None);
    }

    #[test]
    fn strange_answers_are_told_apart() {
        let a = about("0.2.0", "S.exe", &data());
        let (s, key) = sign(&a);
        let check = |a: &[u8], s: &[u8]| {
            let address = site(vec![("latest.json", a.to_vec()), ("latest.json.sig", s.to_vec())]);
            Updates { address, key: key.clone(), current: "0.1.0".into() }.check().map(|r| r.is_some())
        };
        assert_eq!(check(&a, s.as_bytes()), Ok(true));
        let page = b"\n<!DOCTYPE html><title>Sign in</title>";
        assert_eq!(check(page, page), Err(UpdateError::Network), "a sign-in page is not a forged update");
        assert_eq!(check(&a[..50], s.as_bytes()), Err(UpdateError::Untrusted));
        assert_eq!(check(&a, b"\xff\xfe"), Err(UpdateError::Untrusted));
        assert_eq!(check(&vec![b' '; 50_000_000], s.as_bytes()), Err(UpdateError::Untrusted));
        let odd = br#"{"version":"0.2.0"}"#;
        assert_eq!(check(odd, sign(odd).0.as_bytes()), Err(UpdateError::Untrusted));
        let sum = String::from_utf8(a.clone()).unwrap().replace(&hex(&Sha256::digest(data())), "../x");
        assert_eq!(check(sum.as_bytes(), sign(sum.as_bytes()).0.as_bytes()), Err(UpdateError::Untrusted));
    }

    #[test]
    fn redirects_are_followed_but_not_forever() {
        let a = about("0.2.0", "S.exe", &data());
        let (s, key) = sign(&a);
        let address = serve(move |name, from, to| match name.strip_prefix("real/") {
            Some(name) => honest(to, name, from, &a, &s, &data()),
            None if name.starts_with("loop") => head(to, "302 Found", "Location: /loop\r\n", 0),
            None => head(to, "302 Found", &format!("Location: /real/{name}\r\n"), 0),
        });
        let mut updates = Updates { address, key, current: "0.1.0".into() };
        let folder = folder("redirects");
        let release = updates.check().unwrap().unwrap();
        assert!(updates.download(&release, &folder.0, |_, _| true).is_ok());
        updates.address += "/loop";
        assert_eq!(updates.check(), Err(UpdateError::Network));
    }

    #[test]
    fn a_release_published_during_the_check_is_not_called_forged() {
        let (old, new) = (about("0.2.0", "S.exe", b"old"), about("0.3.0", "S.exe", b"new"));
        let (s, key) = sign(&new);
        let first = AtomicBool::new(true);
        let address = serve(move |name, from, to| {
            let a = if name == "latest.json" && first.swap(false, Ordering::Relaxed) { &old } else { &new };
            honest(to, name, from, a, &s, &[]);
        });
        let updates = Updates { address, key, current: "0.1.0".into() };
        assert_eq!(updates.check().unwrap().unwrap().version, "0.3.0");
    }

    /// The disk is really full when SHIRMA_SMALL_DISK is a folder with less than 300 000 bytes free.
    #[test]
    fn a_disk_that_cannot_take_the_file_is_named() {
        let (updates, release) = release(|from, to| honest(to, "S.exe", from, &[], "", &data()));
        let folder = folder("disk");
        std::fs::write(&folder.0, "a file, not a folder").unwrap();
        assert_eq!(updates.download(&release, &folder.0, |_, _| true), Err(UpdateError::Disk));
        std::fs::remove_file(&folder.0).unwrap();
        if let Some(small) = std::env::var_os("SHIRMA_SMALL_DISK") {
            let small = Folder(PathBuf::from(small).join("update"));
            assert_eq!(updates.download(&release, &small.0, |_, _| true), Err(UpdateError::Disk));
            assert_eq!(files(&small), Vec::<String>::new(), "the space is given back");
        }
    }
}
