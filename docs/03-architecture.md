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
| `scan` | Picture files; cutting the sheet out of a photo |
| `scan_ink` | Rules, coloured ink, pictures of what was not read |
| `scan_page` | Rows, rules and pictures become the blocks of a Word page |
| `scan_regions` | Seals and logos (PP-DocLayoutV4) |
| `layout` | From letters on a page to paragraphs, columns and tables |
| `regions` | Hard pages: is the page one of them, and what stands where on it (docs/16) |
| `pieces`, `turned`, `boxes`, `scene`, `listing`, `curve` | The parts of a hard page: text and tables at their places, turned blocks, letters in boxes, drawings with captions, listings of a program, text along a line |
| `measure` | Hard pages: how wide and large the letters must be in the font that Word will use |
| `check` | Is every letter of a hard page in the Word file once |
| `shape` | Changes of the person on the page: delete, move, add, inside the Word file itself |
| `blocks` | What a new Word document consists of, and writing it |
| `fonts`, `widths` | Fonts of a PDF → fonts of Windows; heights of lines and widths of letters |
| `edit`, `look` | Corrections of the text by the person; small pictures and scanned pages for the window |
| `settings` | What the person has chosen once: speed, kinds to hide |
| `rules` | Finding by rules, references to laws, public names |
| `llm` | The local model: a `llama-server` child process |
| `orphan` | The model process does not outlive the program; priorities |
| `guard` | Safety stops: battery, memory, disk |
| `speed` | Three speeds: how much the program rests while it works |
| `detect` | Rules + model + search across the whole document; doubts and unchecked pages |
| `lang` | Languages, dates, grammatical endings, transliteration |
| `mock` | Choosing mocks |
| `hide` | Replacement, the record of every hidden place, the check for leaks |
| `sanitize` | Removing what is not visible on the page |
| `restore` | Finding mocks in the translation, spelling, assembly |
| `align`, `fit` | Which paragraphs belong together; putting a translated paragraph into the runs of the original |
| `grown` | A longer translation on a hard page: narrower and smaller letters until nothing is touched (docs/16) |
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

Everything is saved at once, encrypted like the rest of the case:

- **Reading.** The case and its source are saved before the first page. Each recognised page and each answer of the model goes into its own small file, named by a hash of what was asked. After a stop or a crash the same steps run again and take the ready answers; only the unfinished page is read again. When the document is read, these files are removed.
- **Decisions and corrections** are written with the case, in one file, before the window sees them. Corrections of the text are kept as a list of changes over the stored document, so a file saved earlier is always restored to the text it was made from.
- **The translation**, the corrected spellings, the values put in place by hand and the changes of its text are kept until the end of the case. The changes are patches over the file as it came; everything reads it through one function, so paragraph numbers agree.
- **Removed things** are kept in the case beside the patches. In the stored text a processing instruction holds the place; it is taken out of everything that is searched, sent or saved as a file.

What is heavy is bounded: a finished case not touched for 30 days loses the pictures of its pages; above 1 GiB in all, the oldest finished cases lose their pictures and then their text, only while their finished file is still on the disk. Unfinished cases are never touched: if they are what fills the disk, the start screen asks to delete what is not needed.

## Document model

`Package` holds the parts of the DOCX file. We change the text in its text nodes and leave the rest of the XML alone. For PDF, the DOCX package is created during reading; from there the path is shared.

The text of a paragraph is assembled from all its pieces (`w:t`), because Word often cuts one word into several. A finding stores positions in the assembled text and is mapped back to the pieces.

A page is a unit of processing. DOCX has no exact pages: we use `lastRenderedPageBreak` and explicit breaks, and also cut at roughly 2500 characters on a paragraph boundary. Pages do not overlap.

## Local model

- `llama-server` from llama.cpp, Vulkan build. The graphics card first; if it does not start, the CPU.
- Random port, `127.0.0.1` only, a random API key for each launch passed through the environment. The server's log is read only for the port and discarded.
- On Windows the child process belongs to a Job Object, on Linux the kernel ends it with its parent: when the program closes, so does the model.
- The answer is constrained by a JSON schema, temperature 0. An unusable answer: the page is split in half, at most twice; then the page is marked as unchecked.
- The processor may take as long as it needs; a graphics card that needs more than 15 minutes counts as failed. Waiting ends when the answer comes, the process dies or the person presses "Stop". A crashed model is started again up to two times, the last time without the graphics card.
- The model is loaded at the first marking and unloaded after five minutes without work.

### Heat

Three speeds: fast, balanced (the default), cool and quiet. Only rests and the number of threads differ, never what the models are asked, so the findings should be the same. This was checked byte for byte for scans, and with the real model on three invented documents: the same report on findings at every speed.

| | Fast | Balanced | Cool and quiet |
|---|---|---|---|
| Rest, as a share of the time just worked | 10 % | 33 % | 120 % |
| Threads of the model without the graphics card, at most | 8 | 4 | 3 |
| Windows EcoQoS | refused | left to Windows | on |

- The model rests between requests: before the next page it waits for a share of the time the last answer took, two minutes at most. It has nothing to do then and uses neither the processor nor the graphics card. It is never stopped from outside.
- So **the longest stretch of full load is one answer about one page** (about 2500 characters). On a busy Ryzen 9 5900HX with integrated graphics it took from half a minute to two minutes. On the target laptop it was not measured; without the graphics card it is several times longer. Splitting pages further would change the findings, so it is not done.
- Reading of scans rests between lines, about every quarter of a second of work, and uses four threads at most.
- A rest is a sleep, never a loop. ONNX Runtime and llama.cpp are told not to spin while they wait.
- One value for the whole process (`speed::set`). A change counts from the next rest, the number of threads from the next start of the model.
- Temperature is not read. The laptop protects itself from overheating in its firmware; the program only works less.

### Safety stops

`guard` asks Windows by documented calls that need no administrator rights.

| What | Limit | What happens |
|---|---|---|
| Battery | below 20 % and no charger | work waits before the next page, says why, goes on by itself with a charger or on a press |
| Memory | less free than the model file and 512 MB | the model does not start; the message says what to close; what was read stays |
| Disk | 2 GB always stay free | a new document is not taken in and a finished file is not written; the message says why |
| Graphics card | 3 failures without 10 good answers in between | the model works without it until the next version of the program, also after a restart |
| Hung card | 15 minutes for one page | counts as a failure |
| Model that keeps dying | 3 unread pages in a row | the rest of the document is left unchecked for a person |

- One model server at most, and never together with the models that read scans. A stop by the person ends the server.
- The server is in a job object that ends it when the program ends or crashes. It has a priority below normal, and so has the thread that reads documents.
- After sleep the work goes on. If the card was lost, the model is started again; time spent asleep counts neither as work nor as a hung card.
- The program never keeps the computer awake, never changes power settings, never starts with Windows and never stops other processes from outside; a test looks for such calls in the source.

Versions and checksums of the models and libraries are in [`models.lock.json`](../models.lock.json).

## Past projects: what we took

| From | What |
|---|---|
| re-traductor | The approach to `llama-server` on different OSes, pinned models with sha256, the CI matrix, the Inno Setup installer for the current user, protection against orphaned processes |
| holovoice | Shipping updates through GitHub Releases. There, updates are not checked by signature; here a signature is mandatory |
| inboxscout | Rules against instructions inside a document: the model has no tools, the answer strictly follows the schema |
| agent-desk | Checking the output for leaks as the last step |

## Comparing pages

`Unread.compare` in the case means that a PDF or a picture has been read and waits for the person; the search has not begun and nothing can be marked or saved. The source and the pieces of the reading stay until then, so turning one page reads only that page again. The command `compare` gives the window the XML of the document, its headers and footers with the corrections applied. `ui/sheets.js` draws exactly the subset of WordprocessingML that `blocks.rs` writes: **a new element in the writer needs a line in the renderer.** A document changed in Word comes with its styles and lists and is put into the same words first (see [Documents](06-documents.md#a-document-changed-in-word)). Pages are broken by CSS columns: the text of a section stands in columns of the size of its text area, one column is one sheet; pictures and tables anchored to the page are placed over it. No library and no network.

**Changing things on the page.** The Word file is the only model of the document. The window knows a thing by its part, its kind (`p`, `t`, `r`, `d`: paragraph, table, row, drawing) and its number among those in the part; `state`, a hash of the parts, goes with every command, so a number never points into a file that has changed. `compare_change` lets `shape.rs` change the XML by cutting and inserting exact ranges, and the answer is the whole document again.
- During a step `shape` puts instructions of its own into the XML: before the chosen things, before every paragraph with its number, and where the pages begin. Doubts, page starts and page pictures are carried by these marks, not guessed from the text.
- The end of a section, a page break and things anchored to a paragraph stay when its text goes or moves: a paragraph without height holds them.
- A step is stored in the case as patches together with what was known before and after it (`Trail`), so undo and redo survive a restart.
- `Case.other` holds the other form of the document with its own part, patches and steps. The first switch makes it from the pieces of the reading, without recognition.
