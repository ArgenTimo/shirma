# Security

## What we protect

The content of documents and the "mock → original" table.

| Threat | Measure |
|---|---|
| Missed data goes to the cloud | Three search layers, mandatory human review, a file check before saving |
| Data in invisible parts of the file | Full traversal of DOCX parts, property cleaning, picture replacement |
| A person can be recognised from the meaning of the text | The program does not solve this; a warning on the review screen |
| Someone else's access to cases on disk | XChaCha20-Poly1305 encryption, key in DPAPI (Windows) or Secret Service (Linux) |
| Old cases pile up | Deletion 30 days after completion, a "Delete now" button |
| Update substitution | Signature, public key built into the program; installation is impossible without a valid signature |
| Model substitution | sha256 on installation and update |
| Another program accesses the model | `127.0.0.1`, random port and key |
| Malicious DOCX or PDF | Size and nesting limits, external links are not opened, macros are not executed or carried over |
| Content in logs | Error types without document text; a test with a marker that is searched for in the logs |

The document with mocks that the program produces is not encrypted: it is meant for sending. The finished translation contains real data and lies where the person saved it. The program says so.

## Network

The only address is the project's releases page on GitHub. The request is sent by the "Update" button and contains nothing but the version number. Test: the full path of a document works with the network turned off.

## Before starting work with real documents

The user must find out whether the employer allows anonymised texts to be sent to an external service and considers this kind of data replacement sufficient. The program is not responsible for that permission.
