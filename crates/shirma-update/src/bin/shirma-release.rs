//! For the program's owner: the release key and signature.
//!
//! shirma-release key <key file>                                         create a key, show the public part
//! shirma-release public <key file>                                      show the public part of a key
//! shirma-release sign <key file> <installer.exe> <version> <what's new>   latest.json and its signature alongside

use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};
use shirma_update::{hex, read, signed_bytes, unhex};
use std::error::Error;
use std::io::Write;
use std::path::Path;

fn load(path: &str) -> Result<SigningKey, Box<dyn Error>> {
    let key: [u8; 32] = unhex(&std::fs::read_to_string(path)?)
        .and_then(|k| k.try_into().ok())
        .ok_or("the file does not contain a key")?;
    Ok(SigningKey::from_bytes(&key))
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["key", path] => {
            let mut raw = [0u8; 32];
            getrandom::fill(&mut raw).map_err(|_| "no random numbers")?;
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options.open(path)?.write_all(hex(&raw).as_bytes())?;
            println!("{}", hex(SigningKey::from_bytes(&raw).verifying_key().as_bytes()));
        }
        ["public", key] => println!("{}", hex(load(key)?.verifying_key().as_bytes())),
        ["sign", key, installer, version, notes] => {
            let key = load(key)?;
            let installer = Path::new(installer);
            let data = std::fs::read(installer)?;
            let file = installer.file_name().and_then(|n| n.to_str()).ok_or("unusable file name")?;
            let about = serde_json::json!({
                "version": version, "notes": notes, "file": file, "size": data.len(), "sha256": hex(&Sha256::digest(&data)),
            })
            .to_string();
            let signature = hex(&key.sign(&signed_bytes(about.as_bytes())).to_bytes());
            // Check with the same code the program uses.
            let public = hex(key.verifying_key().as_bytes());
            read(about.as_bytes(), &signature, &public, "0.0.0")
                .map_err(|e| format!("{e:?}"))?
                .ok_or("version 0.0.0")?;
            let folder = installer.parent().unwrap_or(Path::new("."));
            std::fs::write(folder.join("latest.json"), about)?;
            std::fs::write(folder.join("latest.json.sig"), signature)?;
        }
        _ => {
            return Err(
                "shirma-release key <file> | public <key> | sign <key> <installer> <version> <what's new>".into()
            );
        }
    }
    Ok(())
}
