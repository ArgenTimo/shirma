# Security

## What we protect

The content of documents and the "mock → original" table.

| Threat | Measure |
|---|---|
| Missed data goes to the cloud | Three search layers, human review with every doubt answered, a check before saving that shows the exact words left visible |
| Data in invisible parts of the file | Search in all text parts, cleaning of properties and attributes, removal of unknown parts, picture replacement |
| A person can be recognised from the meaning of the text | The program does not solve this and does not warn about it yet |
| Someone else's access to cases on disk | XChaCha20-Poly1305 encryption, key protected by DPAPI (Windows) or kept in a file readable only by its owner (Linux) |
| Old cases pile up | A "Delete" button for each document. There is no automatic deletion: an [open question](13-open-questions.md) |
| Update substitution | ed25519 signature, public key built into the program; the button installs nothing without a valid signature and checksum |
| Model substitution | Not checked when the program starts, only that the file exists: an [open question](13-open-questions.md). Checksums for the build are in `models.lock.json` |
| A hidden place cannot be restored | A record for every hidden place, checked before the file is made; without it there is no file |
| Another program accesses the model | `127.0.0.1`, random port and key |
| Malicious DOCX or PDF | Size limits, external links are not opened, macros are not executed or carried over, scripts in a PDF are not run |
| Content in logs | The program writes no logs; the model's log is discarded; error types carry no document text |

The document with mocks that the program produces is not encrypted: it is meant for sending. The finished translation contains real data and lies where the person saved it. The program does not remind about this yet.

## Network

The only address is the project's releases page on GitHub. The request is sent by the "Update" button and contains nothing about the documents, the user or the installed version.

Proof on Windows: in the `windows-check` workflow the firewall blocks all outgoing connections of the program, `llama-server` and WebView2. The update button then reports that there is no connection, and the full path works: a PDF is hidden and restored, a scan is read. This passed on Windows Server 2025 with 0.2.0 (29.12.2026).

## Before starting work with real documents

The user must find out whether the employer allows anonymised texts to be sent to an external service and considers this kind of data replacement sufficient. The program is not responsible for that permission.
