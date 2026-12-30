# Backlog after 1.0

1. **Photos of documents.** Done in 0.4: the sheet is found, straightened, flattened and lit evenly. Left: HEIC, stitching several pictures together, strongly crumpled sheets (candidate: the UVDoc model).
2. **Handwriting recognition** (owner's request): forms filled in by hand, notes, signatures with the name written out. The same five languages. Start with a measurement: the model card of `PP-OCRv6_medium_rec_cyrillic` claims handwritten Cyrillic; for Latin script a model has to be found. Text recognised from handwriting is always treated as a doubtful place: we show it next to the scan fragment, the person confirms. Handwritten digits are verified by checksum where there is one.
3. Seals and stamps.
4. Spelling memory: "this client is always written this way". Encrypted, optional.
5. Excel, PowerPoint, RTF, ODT.
6. Bilingual output: original and translation side by side.
7. Fine-tuning the small search model on synthetic data to replace the large one.
8. Interface in other languages.
9. Draft translation by a local model, without an external service.
10. macOS.
11. **Next version: marking what is wrong on a page** (owner's request). On the step "compare" the person draws a frame around a place that came out wrong and writes a comment in their own words; the local model then tries to repair exactly that place, and the page is shown again. Nothing leaves the computer.
12. Several documents in a queue, parallel loading. Postponed by the owner; an unfinished branch `queue` exists.
13. Processing modes a person understands at once: "faster" or "more exact, but longer" (more steps, more readers, a second look at doubtful places). Low priority. Separate from the speed modes, which are about heat.
14. Very hard layouts: certificates with borders and backgrounds, comb fields, tables with diagonal cells, stamps over text, text on its side. Step by step: every page is cut into regions, every region gets the tool that suits it.
