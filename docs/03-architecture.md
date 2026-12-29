# Architecture

```
┌──────────────── Shirma (one process, Tauri 2) ────────────────┐
│ interface (TypeScript) ── commands/events ── shirma-app       │
│                                                │              │
│                                          shirma-core          │
│    ┌──────────┬───────────┬──────────┬─────────┼─────────┐    │
│  docx        pdf        detect      mock     restore   vault  │
└───────────────┼───────────┼───────────────────────────────────┘
          PDFium, ONNX   llama-server (child process, 127.0.0.1)
```

## Modules (Cargo workspace)

| Crate | Responsible for |
|---|---|
| `shirma-core` | The whole core, without the interface. Modules: `xml`, `docx`, `sanitize`, `rules`, `llm`, `detect`, `mock`, `restore`, `vault`, `pdf` |
| `shirma-cli` | The same from the command line, for tests and CI |
| `shirma-app` | Tauri: windows, commands, updating |

The core is one crate with modules: the parts are closely tied by shared types, and separate crates would only add glue.

## Steps and contracts

Each step takes the saved state of the case and writes a new one, so work resumes from the last finished page.

| Step | Input → output | Check |
|---|---|---|
| Reading | file → `Document` | writing without changes gives the same appearance |
| Marking | page → `Vec<Finding>` | the finding's text exactly matches the place in the document |
| Consolidation | findings → `Vec<Entity>` | every finding belongs to one record |
| Replacement | document + records → DOCX | a search for originals across the whole file found nothing |
| Mock search | translation + records → `Vec<Match>` | every record is found or is in the not-found list |
| Assembly | frame + translation → DOCX | the file opens, no mocks are left in it |

## Document model

`Document` holds the original DOCX package and references to the text nodes in it. We change the text in the nodes and leave the rest of the XML alone. For PDF, the DOCX package is created during reading; from there the path is shared.

The text of a paragraph is assembled from all its pieces (`w:t`), because Word often cuts one word into several. A finding stores positions in the assembled text and is mapped back to the pieces.

A page is a unit of processing, not of storage. DOCX has no exact pages: we use `lastRenderedPageBreak` and explicit breaks; if there are none, we cut at roughly 2500 characters on a paragraph or table row boundary.

## Local model

- `llama-server` from the official llama.cpp release, Vulkan build; CPU if the graphics card is not suitable.
- Random port, `127.0.0.1` only, a random API key for each launch, request logging turned off.
- The child process belongs to a Windows Job Object: when the program closes, so does it.
- The answer is constrained by a JSON schema, temperature 0. Pages overlap slightly.
- The model is loaded at the first marking and unloaded after idling.

## Past projects: what we take

| From | What |
|---|---|
| re-traductor | The approach to `llama-server` on different OSes, GPU selection, `models.lock.json` with sha256, the CI matrix, the Inno Setup installer for the current user, protection against orphaned processes |
| holovoice | Shipping updates through GitHub Releases. There, updates are not checked by signature; here a signature is mandatory |
| inboxscout | Rules against instructions inside a document: the model has no tools, the answer strictly follows the schema |
| agent-desk | Checking the output for leaks as the last step |

The code of these projects is in Python and JavaScript, so we carry over decisions, not files.
