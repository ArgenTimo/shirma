# Roadmap

The order is chosen by risk: first, whatever could break the idea. The acceptance criteria below are the plan; the table says how far each task is.

## State of 0.4.0, 30.12.2026

| Task | Status |
|---|---|
| M0-T1 | done: the program and installer build on Linux; the program runs on Linux and on Windows Server 2025 |
| M0-T2 | started: 10 documents out of 50, no tricky set |
| M0-T3 | first measurement done, ADR-003 proposed |
| M1-T1 | done |
| M1-T2 | replacement works; every hidden place has a record checked before saving; no separate tests for headers, footers and footnotes |
| M1-T3 | cleaning and leak check done; the warning shows the exact words left visible |
| M2-T1 | done on the available sets |
| M2-T2 | works without time limits, restarts after a crash; on Linux, on Windows Server 2025 and on Windows 11 for ARM (on the CPU); graphics card on Windows not checked |
| M2-T3 | works; control set 54 of 54, working set 72 of 72, long documents 187 of 189 |
| M2-T4 | progress with elapsed and expected time, cancellation, going on from the same page after a crash; 300 pages not checked |
| M2-T5 | not connected; the program uses one language model |
| M3 | done, except the report on 10 documents (M3-T5); checked on Claude translations, not on ChatGPT |
| M4-T1 | the mock-up was not shown to the user, the window was built straight away |
| M4-T2, T3, T4 | work: several words at once, kinds switched on and off, correcting the text, undo until the program is closed; finished documents are made smaller after 30 days; not checked on 100 pages |
| M5-T1 | measured on synthetic scans in five languages: PP-OCR chosen, [ADR-006](adr/README.md) |
| M5-T4 | scans, photos and pictures are read with a layout model and two readers; stamps, signatures and doubtful places stay as pictures; pages are compared with the original by the person; numbers in [12-models.md](12-models.md); not checked on real scans |
| M5-T2 | fonts, tables, headers, stamps and page breaks of 13 invented documents are kept: 0.0% letter errors, right page count in 13 of 13; charts and formulas fall apart |
| M5-T3 | tables with and without lines, forms with filled-in lines; tick boxes stay pictures on scans |
| M6-T1 | both installers work on Windows Server 2025 and Windows 11 for ARM for a user without administrator rights and without a network (`.github/workflows/windows-check.yml`); an ordinary Windows 11 laptop with a graphics card not checked |
| M6-T2 | "Update" button, signature and checksum verification done; no rollback to the previous version |
| M6-T3 | a release is made with a command on the owner's machine, not by tag |
| M7 | not started |

**Postponed: a queue of files.** The start of that work is kept, see [11-backlog.md](11-backlog.md). One document is processed at a time.

## M0. Foundation

- **M0-T1.** Workspace, CI (Linux + Windows), pinned versions. *AC:* an empty program builds and runs on both systems.
- **M0-T2.** Synthetic set with answers: 5 languages, 10 documents each, and a tricky set. *AC:* the measuring tool prints recall by type and language.
- **M0-T3.** Choosing a model on this set: 4B against small NER models, with rules. *AC:* a table in `12-models.md`, ADR-003 accepted.

## M1. Word there and back

- **M1-T1.** Reading and writing DOCX. *AC:* writing without changes does not alter any part of the document; the rendering matches.
- **M1-T2.** Replacement inside cut pieces, tables, headers and footers, footnotes, text boxes, tracked changes. *AC:* replacement and reverse replacement give the original text and appearance.
- **M1-T3.** Property cleaning, pictures → placeholders → back. *AC:* the leak test passes.

## M2. Search

- **M2-T1.** Rules and the safety net for digits. *AC:* 100% of numbers, accounts, phones and email on the set. The net was later removed: ordinary numbers stay open, see [Detection](04-detection.md).
- **M2-T2.** The module `llm` of `shirma-core`: launch, GPU/CPU selection, schema, restart. *AC:* works on Linux and Windows; no processes remain after the program crashes.
- **M2-T3.** Consolidation across the document, grammatical cases, initials, doubtful places. *AC:* the Q1 threshold.
- **M2-T4.** Large documents: progress, cancellation, resuming. *AC:* 300 pages, the process is killed halfway, the work is completed without re-marking what was finished.
- **M2-T5.** GLiNER2 through ONNX Runtime in Rust. *AC:* the same findings as the original version; seconds per 10 pages.

## M3. Mocks and restoring

- **M3-T1.** Dictionaries and mock selection. *AC:* no matches with the original or with each other, grammatical case and gender preserved on the set.
- **M3-T2.** Finding mocks in the translation. *AC:* 100% on predictable distortions, the rest in the list.
- **M3-T3.** Spelling in another language. *AC:* all types and language pairs covered by tests, disputed ones require confirmation.
- **M3-T4.** Assembly into the frame of the original. *AC:* styles and tables in place; the three structure cases covered.
- **M3-T5.** Check on a real AI with made-up documents. *AC:* 10 documents, 4 directions, a report on losses. **Decision point:** if restoring is unreliable, we change the form of mocks before starting the interface.

## M4. Window

- **M4-T1.** Mock-up of all screens, shown to the user before coding. *AC:* they explain in their own words what to press on each.
- **M4-T2.** Start, processing, review with highlighting. *AC:* 100 pages scroll smoothly; a finding can be added and removed with the mouse and the keyboard.
- **M4-T3.** Saving, the request for the AI, restoring, the spelling table. *AC:* the full path without the command line.
- **M4-T4.** Cases: encryption, list, resuming, deletion. *AC:* no plain text on disk.

## M5. PDF and scans

- **M5-T1.** OCR measurement in five languages, with `і ў ґ є ї` and mixed Cyrillic and Latin measured separately. *AC:* the model is chosen by the numbers, ADR.
- **M5-T2.** PDF with text → DOCX: paragraphs, columns, fonts, lists. *AC:* the reading order is correct on the set.
- **M5-T3.** Tables with and without lines, merged cells. *AC:* the cells match on the set of forms.
- **M5-T4.** Scans: deskewing, OCR, showing doubtful words next to the scan. *AC:* the threshold from M5-T1.

## M6. Installation and updating

- **M6-T1.** Full installer. *AC:* a clean Windows 11 without the internet, from the click to a ready program without a single technical question.
- **M6-T2.** Update with a signature and rollback. *AC:* 0.9 → 1.0 preserves cases; an invalid signature is rejected; an interrupted download does not break the program.
- **M6-T3.** Release by tag. *AC:* a reproducible build, the key only in GitHub secrets and with the owner.

## M7. Release 1.0

- **M7-T1.** Measurement on the target laptop, tuning the settings. *AC:* Q5.
- **M7-T2.** Testing with a person ([rules](02-ux.md)). *AC:* the full path without hints.
- **M7-T3.** Security check against the [threat list](07-security.md). *AC:* every measure is confirmed by a test or manually.
- **M7-T4.** Trial work on anonymised documents, fixes, release 1.0.

## What can run in parallel

After M0: M1 and M2-T1/T2 are independent. After M1: M5 does not depend on M3 and M4. Checking the installer on a clean Windows (M6-T1) starts with an empty program right after M0, so that trouble with Windows does not surface at the end.
