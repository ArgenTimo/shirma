# Installation and updating

## What the user gets

One file, `Shirma-Setup-<version>.exe` (2.8 GB for 0.2.0, including the model). Double click → «Далее» → «Завершить», and the program opens. Administrator rights and the internet are not needed; the desktop shortcut is created automatically. Steps for the user are in [guide.ru.md](guide.ru.md).

## Two release files

| File | Contents | Purpose |
|---|---|---|
| `Shirma-Setup-<version>.exe` | program, llama-server, PDFium, ONNX Runtime, recognition models, language model | first installation |
| `Shirma-Update-<version>.exe` (60 MB for 0.2.0) | everything except the language model | "Update" button |

The program is in `%LOCALAPPDATA%\Programs\Shirma`. The language model is kept separately, in `%LOCALAPPDATA%\app.shirma.desktop\models`, and an update does not touch it. The recognition models are small and travel with the program. The WebView2 runtime is not included: the program relies on the one in Windows 11.

If a new version ever needs a different language model, there is no way to deliver it by the button yet: a new full installer would be needed.

## Verified limits

- GitHub Releases accepts files **smaller than 2 GiB**. The 4B model weighs 2.74 GB, so the full installer does not fit there. The owner builds it and hands it over personally, while GitHub holds only the updates.
- Inno Setup 6 makes a single `Setup.exe` of up to almost 4 GB, which is also the Windows limit. The full installer fits, but the margin is small.

## How it works (ADR-004)

Both the full installer and the update are made by Inno Setup from one file, `packaging/shirma.iss`: the only difference is the model. It installs for the current user, with a single entry in the Windows list of programs. The model is not compressed: there is almost no gain, and installation takes longer.

## The "Update" button

1. When pressed, the program reads `latest.json` and its signature from the latest release on GitHub. It does not go online by itself, without a press.
2. It checks the ed25519 signature. The description contains the version, size and sha256 of the installer, so signing the description is enough. An older or identical version is not installed.
3. It shows what has changed and asks.
4. It downloads the installer (a broken download continues from where it stopped, also after a restart; without a connection it keeps trying for about five minutes), verifies the checksum of the file on disk, runs it without questions and closes. The installer opens the new version.

The model and cases are kept separately from the program; an update does not touch them. The button works only on Windows. There is no rollback to the previous version yet.

Updates are finished, tested builds, not code from a branch.

## How to release a version

1. Raise `version` in `Cargo.toml` and add the list of this version to `whatsNew` in `crates/shirma-app/ui/texts.js`: up to six points for the least experienced user, one line each, what they can do now and where to press. Check every point against the program. The test `this_version_says_what_is_new` fails without the list.
2. Commit everything on `main`, then `packaging/build-windows.sh` and `packaging/build-installer.sh update`. The build leaves a stamp with the commit and the checksum of the program.
3. `packaging/release.sh "What's new, in Russian" "The same in English"` signs the release and publishes it on GitHub. The first text is shown by the "Update" button. The script refuses a missing or foreign stamp, uncommitted changes, another branch, an existing or older version and a wrong key, and compares the uploaded files with the local ones before publishing.
4. If a model or library changes, update `models.lock.json` in the same commit.
5. Run the `windows-check` workflow: it installs an earlier version, updates it with the button and goes through the whole path with outgoing connections blocked.

Only the owner holds the private key, outside the repository. If the key is lost, installed programs will not accept new updates, so a copy of it is needed in a safe place.

## Windows warnings and blocking

Without a signature, SmartScreen shows a warning that can be passed ("More info" → "Run anyway"). Smart App Control (SAC) is stricter: it blocks an unknown unsigned file, and a single program cannot be let through. This comes from Microsoft's documentation ([SmartScreen](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation), [SAC](https://support.microsoft.com/en-us/windows/smart-app-control-frequently-asked-questions-285ea03d-fa88-4d56-882e-6698afdb7003)); we have not seen either with our installer. We do not trick the protection; we make the program trusted.

There is no Windows signature. The plan in case SAC is on:

1. **Microsoft Store (main path).** Microsoft signs the MSIX package for free, registration as an individual developer is free, an identity document and a selfie are needed. According to answers on the Microsoft forum, SAC lets programs from the Store through; verify on the first build. Updates then go through the Store, and the model is delivered as a separate package or downloaded: check the size limits.
2. **Our own OV certificate** from an authority in the Microsoft Trusted Root Program. Paid. All `exe` and `dll` files are signed, including llama-server and PDFium: one unsigned library can cause blocking. SAC sometimes blocks a new program even with a valid signature.
3. **SignPath Foundation**: free signing for open source projects. An open licence and a public repository are required; little-known projects may be refused.
4. **Turn SAC off**: only by decision of the computer's owner. Since the spring 2026 updates it can be turned back on without reinstalling, but there are reports that this ability broke after the October update. Check the build number before turning it off.

Not suitable: a self-signed certificate; Azure Artifact Signing (individuals only in the USA and Canada).

To keep this path open: MSIX does not write to the program folder, so from the very beginning cases and the language model are stored only in the user's data folder.

Diagnostics: "Event Viewer" → CodeIntegrity → Operational; events 3076 and 3077 name the blocked file.

## Linux

`packaging/build-linux.sh` builds the window in a container, `packaging/build-linux-app.sh` puts the program together in `target/linux-app`. The language model is copied separately. There is no package (AppImage or `.deb`) and no update button. Needed by the developer and as a portability check.
