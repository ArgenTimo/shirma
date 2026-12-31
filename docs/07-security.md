# Security

## What we protect

The content of documents and the "mock → original" table.

| Threat | Measure |
|---|---|
| Missed data goes to the cloud | Three search layers, human review with every doubt answered, a check before saving that shows the exact words left visible |
| Data in invisible parts of the file | Search in all text parts, cleaning of properties and attributes, removal of unknown parts, picture replacement, removal of SVG copies of pictures (`svgBlip`) and of packed copies of shapes (`o:gfxdata`) |
| A person can be recognised from the meaning of the text | The program does not solve this and does not warn about it yet |
| Someone else's access to cases on disk | XChaCha20-Poly1305 encryption, key protected by DPAPI on Windows; on Linux a plain file with mode 0600: any program of the same user can read it. A system key store is an [open question](13-open-questions.md) |
| Old cases pile up | A "Delete" button for each document. Page pictures of finished cases are removed after 30 days, more when the total passes 1 GiB, see [Architecture](03-architecture.md#steps-and-checks). The replacement table of a finished case stays until "Delete" |
| Update substitution | ed25519 signature, public key built into the program; the button installs nothing without a valid signature and checksum |
| Model substitution | Not checked when the program starts, only that the file exists: an [open question](13-open-questions.md). Checksums for the build are in `models.lock.json` |
| A hidden place cannot be restored | A record for every hidden place, checked before the file is made; without it there is no file |
| Another program accesses the model | `127.0.0.1`, random port and key |
| Malicious DOCX or PDF | Size limits, external links are not opened, macros are not executed or carried over, scripts in a PDF are not run |
| Content in logs | The program writes no logs; the model's log is discarded; error types carry no document text |

While a document is being changed in Word, its working copy lies unencrypted in the folder of the case; it is removed as soon as the changes are taken or cancelled. Word may keep the name in its list of recent files and its own recovery copy: the program does not touch these.

The document with mocks that the program produces is not encrypted: it is meant for sending. The finished translation contains real data and lies where the person saved it. The program does not remind about this yet.

## Where files lie and what deletion removes

- **OneDrive.** If "Documents" lies in OneDrive, its files go to the cloud. Then, and also when the folder does not exist or refuses, the program saves to the folder `Ширма` in the user's home folder.
- **Deleting a document** also deletes the files the program made for it: the ones with mocks and the finished translation. If one of them is open, nothing is deleted. A file the person has changed stays, and the program names it. The original is never touched.
- **Removing the program** keeps the encrypted cases, their key and the finished files; the browser cache and downloaded updates are removed.

## Ways around the search

`crates/shirma-core/tests/privacy.rs` holds 26 ways to get real data into the file for the translator, found by an audit of 0.2.0: words in the document that tell the model to return nothing, other spellings of a found name, logins, invoice numbers that look like a law, Latin text in the markup. All are closed since 0.3.0. When the model names little or nothing on a page with visible names, the page is asked again and, if that does not help, has to be read by the person.

## Network

The only address is the project's releases page on GitHub. The request is sent by the "Update" button and contains nothing about the documents, the user or the installed version.

Proof on Windows: in the `windows-check` workflow the firewall blocks all outgoing connections of the program, `llama-server` and WebView2. The update button then reports that there is no connection, and the full path works: a PDF is hidden and restored, a scan is read. This passed on Windows Server 2025 and on Windows 11 (ARM, x64 program under emulation) with 0.2.0 (29.12.2026).

## Before starting work with real documents

The user must find out whether the employer allows anonymised texts to be sent to an external service and considers this kind of data replacement sufficient. The program is not responsible for that permission.
