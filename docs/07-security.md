# Security

## What we protect

The content of documents and the "mock → original" table.

| Threat | Measure |
|---|---|
| Missed data goes to the cloud | Three search layers, human review with every doubt answered, a check before saving that shows the exact words left visible |
| Data in invisible parts of the file | Search in all text parts, cleaning of properties and attributes, removal of unknown parts, picture replacement |
| A person can be recognised from the meaning of the text | The program does not solve this and does not warn about it yet |
| Someone else's access to cases on disk | XChaCha20-Poly1305 encryption, key protected by DPAPI on Windows; on Linux a plain file with mode 0600: any program of the same user can read it. A system key store is an [open question](13-open-questions.md) |
| Old cases pile up | A "Delete" button for each document. There is no automatic deletion: an [open question](13-open-questions.md) |
| Update substitution | ed25519 signature, public key built into the program; the button installs nothing without a valid signature and checksum |
| Model substitution | Not checked when the program starts, only that the file exists: an [open question](13-open-questions.md). Checksums for the build are in `models.lock.json` |
| A hidden place cannot be restored | A record for every hidden place, checked before the file is made; without it there is no file |
| Another program accesses the model | `127.0.0.1`, random port and key |
| Malicious DOCX or PDF | Size limits, external links are not opened, macros are not executed or carried over, scripts in a PDF are not run |
| Content in logs | The program writes no logs; the model's log is discarded; error types carry no document text |

The document with mocks that the program produces is not encrypted: it is meant for sending. The finished translation contains real data and lies where the person saved it. The program does not remind about this yet.

## Decided, not in 0.2.0

These changes are being made for the next version:

- **OneDrive.** If "Documents" lies in OneDrive, its files go to the cloud. Then the program saves to the folder `Ширма` in the user's home folder instead.
- **Deleting a document** also deletes the files the program made for it: the one with mocks and the finished translation. The original is not touched. In 0.2.0 only the encrypted case is deleted.
- **Dates far from the others**, such as a date of birth, get their own shift: with one shift for the whole document, one guessed date gives away all of them.
- **An empty model answer** on a page with names makes the page unchecked. In 0.2.0 an empty answer is accepted, and only names inside sentences are shown, as doubts.

## Network

The only address is the project's releases page on GitHub. The request is sent by the "Update" button and contains nothing about the documents, the user or the installed version.

Proof on Windows: in the `windows-check` workflow the firewall blocks all outgoing connections of the program, `llama-server` and WebView2. The update button then reports that there is no connection, and the full path works: a PDF is hidden and restored, a scan is read. This passed on Windows Server 2025 with 0.2.0 (29.12.2026).

## Before starting work with real documents

The user must find out whether the employer allows anonymised texts to be sent to an external service and considers this kind of data replacement sufficient. The program is not responsible for that permission.
