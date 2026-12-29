# Architecture

```
┌──────────────── Shirma (one process, Tauri 2) ────────────────┐
│ window (HTML, JavaScript) ── commands ── shirma-app           │
│                                            │         │        │
│                                       shirma-core  shirma-update ──► GitHub Releases
│                                            │                  │      (only on a button press)
└────────────┬───────────────────────────────┼──────────────────┘
      PDFium, ONNX Runtime             llama-server
      (libraries in the process)       (child process, 127.0.0.1)
```

## Crates (Cargo workspace)

| Crate | Responsible for |
|---|---|
| `shirma-core` | The whole core, without the interface and without the network |
| `shirma-cli` | The same from the command line, for tests and measurements; with the feature `preview` it also serves the window to a browser |
| `shirma-app` | The window (Tauri): passes commands to the core, opens files, runs the update |
| `shirma-update` | Checks, downloads and verifies an update; the only code that goes online. The tool `shirma-release` signs a release |

## Modules of the core

| Module | Responsible for |
|---|---|
| `desk` | The whole user journey: commands in, data for the window out; one worker thread for the model |
| `docx`, `xml` | Reading and writing DOCX: only the text changes |
| `pdf` | Letters, lines and pictures of a PDF page through PDFium |
| `ocr` | Reading scanned pages through ONNX Runtime |
| `layout` | From letters on a page to paragraphs, columns and tables of a Word document |
| `rules` | Finding by rules, references to laws, public names |
| `llm` | The local model: a `llama-server` child process |
| `orphan` | The model process does not outlive the program |
| `detect` | Rules + model + search across the whole document; doubts and unchecked pages |
| `lang` | Languages, dates, grammatical endings, transliteration |
| `mock` | Choosing mocks |
| `hide` | Replacement, the record of every hidden place, the check for leaks |
| `sanitize` | Removing what is not visible on the page |
| `restore` | Finding mocks in the translation, spelling, assembly |
| `numbering` | Words in automatic numbering («Статья %1.») |
| `vault` | Encrypted cases on disk |
| `texts` | Localisation: all messages of the core and names of saved files |

The core is one crate with modules: the parts are closely tied by shared types, and separate crates would only add glue.

## Steps and checks

| Step | Input → output | Check |
|---|---|---|
| Reading | file → `Package` + paragraphs | writing without changes gives the same parts byte for byte |
| Marking | page → findings | the finding's text exactly matches a place in the document |
| Consolidation | findings → findings, doubts, unchecked pages | an answer that cannot be matched becomes a doubt or an unchecked page |
| Replacement | document + findings → DOCX + records | every hidden place has a record with exactly this mock in exactly this position; a search for originals in the text found nothing |
| Assembly | original + translation + records → DOCX | every record is found or is in the not-found list; words resembling mocks are listed |

The case is saved after reading and after every edit. Reading itself is not saved page by page: an interrupted document is read again from the beginning.

## Document model

`Package` holds the parts of the DOCX file. We change the text in its text nodes and leave the rest of the XML alone. For PDF, the DOCX package is created during reading; from there the path is shared.

The text of a paragraph is assembled from all its pieces (`w:t`), because Word often cuts one word into several. A finding stores positions in the assembled text and is mapped back to the pieces.

A page is a unit of processing. DOCX has no exact pages: we use `lastRenderedPageBreak` and explicit breaks, and also cut at roughly 2500 characters on a paragraph boundary. Pages do not overlap.

## Local model

- `llama-server` from llama.cpp, Vulkan build. The graphics card first; if it does not start, the CPU.
- Random port, `127.0.0.1` only, a random API key for each launch passed through the environment. The server's log is read only for the port and discarded.
- On Windows the child process belongs to a Job Object, on Linux the kernel ends it with its parent: when the program closes, so does the model.
- The answer is constrained by a JSON schema, temperature 0. An unusable answer: the page is split in half, at most twice; then the page is marked as unchecked.
- There is no time limit on starting or answering. Waiting ends when the answer comes, the process dies or the person presses "Cancel". A crashed model is started again up to two times, the last time without the graphics card.
- The model is loaded at the first marking and unloaded after five minutes without work.

Versions and checksums of the models and libraries are in [`models.lock.json`](../models.lock.json).

## Past projects: what we took

| From | What |
|---|---|
| re-traductor | The approach to `llama-server` on different OSes, pinned models with sha256, the CI matrix, the Inno Setup installer for the current user, protection against orphaned processes |
| holovoice | Shipping updates through GitHub Releases. There, updates are not checked by signature; here a signature is mandatory |
| inboxscout | Rules against instructions inside a document: the model has no tools, the answer strictly follows the schema |
| agent-desk | Checking the output for leaks as the last step |
