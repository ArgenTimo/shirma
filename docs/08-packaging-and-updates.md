# Installation and updating

## What the user gets

One file, `Shirma-Setup.exe` (about 3 GB, including the model). Double click → "Install" → "Open". Administrator rights and the internet are not needed; the desktop shortcut is created automatically.

## Two release files

| File | Contents | Purpose |
|---|---|---|
| Full installer | program, llama-server, PDFium, OCR, WebView2, model | first installation |
| Update | everything except the models | "Update" button |

The models are kept separately from the program, in `%LOCALAPPDATA%\Shirma\models`, and an update does not touch them. If a new version needs a different model, the program states the size and downloads it in parts with a sha256 check. The old one is deleted after the new one has been verified.

## Verified limits

- GitHub Releases accepts files **smaller than 2 GiB**. The 4B model weighs 2.74 GB, so the full installer does not fit there. The owner builds it and hands it over personally, while GitHub holds the updates and the model cut into parts.
- Inno Setup 6 makes a single `Setup.exe` of up to almost 4 GB, which is also the Windows limit. The full installer fits, but the margin is small.
- Tauri's built-in updater requires a signature; it cannot be turned off.

## How it works (ADR-004)

Both the full installer and the update are made by Inno Setup from one file, `packaging/shirma.iss`: the only difference is the model. It installs for the current user, with a single entry in the Windows list of programs. The model is not compressed: there is almost no gain, and installation takes longer.

## The "Update" button

1. When pressed, the program reads `latest.json` of the latest release on GitHub. It does not go online by itself, without a press.
2. It checks the ed25519 signature. The description contains the version, size and sha256 of the installer, so signing the description is enough. An older or identical version is not installed.
3. It shows what has changed and asks.
4. It downloads the installer, verifies the checksum, runs it without questions and closes. The installer opens the new version.

The model and cases are kept separately from the program; an update does not touch them. There is no rollback to the previous version yet.

Updates are finished, tested builds, not code from a branch.

## How to release a version

1. Raise `version` in `Cargo.toml`.
2. `packaging/build-windows.sh`, then `packaging/build-installer.sh update`.
3. `packaging/release.sh "What's new"` signs the release and publishes it on GitHub.

Only the owner holds the private key, outside the repository. If the key is lost, installed programs will not accept new updates, so a copy of it is needed in a safe place.

## Windows warnings and blocking

Without a signature, SmartScreen shows a warning that can be passed. Smart App Control (SAC) is stricter: it blocks an unknown unsigned file. We do not trick the protection; we make the program trusted.

There is no Windows signature for 1.0. The plan in case SAC is on:

1. **Microsoft Store (main path).** Microsoft signs the MSIX package for free, registration as an individual developer is free, an identity document and a selfie are needed. According to answers on the Microsoft forum, SAC lets programs from the Store through; verify on the first build. Updates then go through the Store, and the model is delivered as a separate package or downloaded: check the size limits.
2. **Our own OV certificate** from an authority in the Microsoft Trusted Root Program. Paid. All `exe` and `dll` files are signed, including llama-server and PDFium: one unsigned library can cause blocking. SAC sometimes blocks a new program even with a valid signature.
3. **SignPath Foundation**: free signing for open source projects. An open licence and a public repository are required; little-known projects may be refused.
4. **Turn SAC off**: only by decision of the computer's owner. Since the spring 2026 updates it can be turned back on without reinstalling, but there are reports that this ability broke after the October update. Check the build number before turning it off.

Not suitable: a self-signed certificate; Azure Artifact Signing (individuals only in the USA and Canada).

To keep this path open: MSIX does not write to the program folder, so from the very beginning cases and models are stored only in the user's data folder.

Diagnostics: "Event Viewer" → CodeIntegrity → Operational; events 3076 and 3077 name the blocked file.

## Linux

AppImage or `.deb` from the same build, the model is downloaded separately. Needed by the developer and as a portability check.
