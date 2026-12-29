# Backlog after 1.0

1. **Photos of documents.** Finding the sheet in the picture, correcting perspective, shadows and curvature, stitching several pictures together, then the scan path from M5. Candidates: PP-OCRv6, the sheet-straightening model from PaddleOCR.
2. **Handwriting recognition** (owner's request): forms filled in by hand, notes, signatures with the name written out. The same five languages. Start with a measurement: the model card of `PP-OCRv6_medium_rec_cyrillic` claims handwritten Cyrillic; for Latin script a model has to be found. Text recognised from handwriting is always treated as a doubtful place: we show it next to the scan fragment, the person confirms. Handwritten digits are verified by checksum where there is one.
3. Seals and stamps.
4. Spelling memory: "this client is always written this way". Encrypted, optional.
5. Excel, PowerPoint, RTF, ODT.
6. Bilingual output: original and translation side by side.
7. Fine-tuning the small search model on synthetic data to replace the large one.
8. Interface in other languages.
9. Draft translation by a local model, without an external service.
10. macOS.
