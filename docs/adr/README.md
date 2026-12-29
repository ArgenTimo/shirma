# Decisions

| No. | Decision | Status |
|---|---|---|
| 001 | Rust + Tauri 2 | Accepted (Rust is the owner's wish) |
| 002 | One file with mocks instead of two | Accepted by the owner |
| 003 | Two models: the fast GLiNER2 and the thorough Qwen3.5-4B | Proposed based on the [measurement](../12-models.md); waiting for GLiNER2 in Rust (M2-T5) |
| 004 | Two installers, the model separate from updates | Proposed, waiting for a check on Windows |
| 005 | The original as the assembly frame | Proposed, waiting for M3-T5 |

**001.** The core is in Rust: one executable file, fast work with large documents, shared code for Windows and Linux. The interface is through Tauri: the system WebView2, good accessibility, a ready-made updater with signatures. Rejected: Electron (larger, a second language in the core), egui (weaker text handling and screen reader support).

**002.** The protection is the same, the context for translation is better, there is nothing to stitch together. The price: the whole document goes for translation, not a part of it.

**003.** The rules and GLiNER2 mark the document immediately, then Qwen3.5-4B rereads the pages and adds what was missed. The findings add up. A short document is checked by both; on hundreds of pages the person sees the marking immediately, while the thorough check follows, and saving waits for it to finish. If GLiNER2 with the rules matches Qwen on a large set, the large model will remain only for the spelling of job titles or go away entirely, and the installer will become half the size.

**004.** The reason: the 2 GiB per file limit in GitHub Releases, and the fact that the model changes much less often than the program.

**005.** The external service may return a Word file with lost formatting. By taking only the text from it, we do not depend on that. The risk: the service changes the order or number of paragraphs; fallback cases are described for this.
