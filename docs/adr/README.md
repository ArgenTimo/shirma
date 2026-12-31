# Decisions

| No. | Decision | Status |
|---|---|---|
| 001 | Rust + Tauri 2 | Accepted (Rust is the owner's wish) |
| 002 | One file with mocks instead of two | Accepted by the owner |
| 003 | Two search models: the fast GLiNER2 and the thorough Qwen3.5-4B | Proposed based on the [measurement](../12-models.md); waiting for GLiNER2 in Rust (M2-T5). 0.2.0 uses only Qwen3.5-4B |
| 004 | Two installers, the model separate from updates | Proposed; in use. Checked on Windows Server 2025, waiting for Windows 11 |
| 005 | The original as the assembly frame | Proposed; in use, waiting for M3-T5 |
| 006 | Scans are read by PP-OCRv6 small (lines) and PP-OCRv5 mobile Cyrillic and Latin (letters) through ONNX Runtime | Proposed; in use since 0.2.0, waiting for the owner |
| 007 | A document made from paper has two forms, "text" (default) and "copy" | Accepted by the owner |
| 008 | Hard pages are cut into regions; only drawings and turned text become text boxes over a picture | Proposed; built, waiting for the owner and a look in Word |

**001.** The core is in Rust: one executable file, fast work with large documents, shared code for Windows and Linux. The interface is through Tauri: the system WebView2, good accessibility, updating with our own small module (`shirma-update`) instead of the built-in one. Rejected: Electron (larger, a second language in the core), egui (weaker text handling and screen reader support).

**002.** The protection is the same, the context for translation is better, there is nothing to stitch together. The price: the whole document goes for translation, not a part of it.

**003.** Not built yet; this is the proposal. The rules and GLiNER2 mark the document immediately, then Qwen3.5-4B rereads the pages and adds what was missed. The findings add up. A short document is checked by both; on hundreds of pages the person sees the marking immediately, while the thorough check follows, and saving waits for it to finish. If GLiNER2 with the rules matches Qwen on a large set, the large model will remain only for the spelling of job titles or go away entirely, and the installer will become half the size.

**004.** The reason: the 2 GiB per file limit in GitHub Releases, and the fact that the model changes much less often than the program.

**005.** The external service may return a Word file with lost formatting. By taking only the text from it, we do not depend on that. The risk: the service changes the order or number of paragraphs; fallback cases are described for this.

**006.** Three small models, about 26 MB together, on the processor, without the internet. The small detector finds lines; the Cyrillic model reads them; the Latin one rereads Latin lines and long numbers, where it is more exact. Apache-2.0. The [measurement](../12-models.md) compares one page per language and quality. Rejected: Tesseract (gave nothing on poor scans). Open: PP-OCRv6_small_rec_cyrillic reads poor Belarusian and Ukrainian pages better and English and Italian ones worse; with the Latin model beside it, it may be the better choice. Compare them inside the program and on real scans before accepting this decision.

Recognition models, checked again on 29.12.2026: PP-OCRv6 small Cyrillic was compared inside the program on 55 invented scan pages with defects (be, uk, ru). It gave 4.7 % letter errors against 2.4 % for the current model, 27 wrong numbers against 6, and 39 pages with an unnoticed error against 4. The current model stays.

**007.** The translator who uses the program wants nothing but text in the file: pictures and exact positions get in the way of editing and are redone after the translation anyway. The full copy stays as the second form. Both are made of the same pages already read, so the form can be changed without reading the scan again. Stamps are left out of the text form without a trace in the file; the window says how many there were and on which page.

**008.** Ordinary pages stay as they are. On a page with drawings, slanted or circular text, every region gets its own tool, and a scene is a picture without letters with text boxes over it. The translator still gets plain paragraphs. The price: such pages are harder to edit. Rejected: the whole page as boxes (a contract could not be edited), EMF (loses dashes and transparency), one box per letter (names could not be found). The plan is in [16-hard-pages](../16-hard-pages.md).
