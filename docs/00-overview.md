# Overview

The documents describe version 0.2.0. What is wanted but not built yet is marked as such or listed in the [roadmap](10-roadmap.md).

## Who it is for

A translator of legal and personal documents. They use technology cautiously and do most of the work by hand. Documents are usually 4–5 pages, sometimes hundreds. Confidential material must not be sent to cloud services; anonymised material may be.

## Path of a document

```
Word (.docx) / PDF
   │  1. Reading       → a PDF becomes a Word document; scans are read on the computer
   │  2. Marking       → rules + local model, page by page
   │  3. Consolidation → the same data is searched for in the whole document
   │  4. Review        → the person looks at the highlighting and corrects it
   │  5. Replacement   → mocks; every place is recorded; check that no originals are left
   ▼
document with mocks.docx ──► translation in an external service ──► translation.docx (or pasted text)
                                                                          │
   ┌──────────────────────────────────────────────────────────────────────┘
   │  6. Recognition   → which document this translation belongs to
   │  7. Spelling      → how the real data is written in the target language; the person confirms
   │  8. Assembly      → mocks are found and replaced; the text goes into the formatting of the original
   ▼
finished translation.docx + a list of what was not found
```

One document is processed at a time. A queue of files is planned next.

## Main decisions

- **One file instead of two.** The document is not split: the AI translator sees the whole context, and the page order cannot break.
- **Steps with verifiable input and output.** One language model (Qwen3.5-4B) works in steps 2 and 7. Three small recognition models read scans in step 1. Ordinary code does the rest. A second, faster search model is only proposed ([ADR-003](adr/README.md)).
- **The original serves as the frame.** Formatting is taken from it, not from the file returned by the external service, as long as the paragraphs match.

## Glossary

| Word | Meaning |
|---|---|
| Finding | A place in the text with confidential data |
| Doubt | A place about which the person must decide: hide or leave |
| Mock | A made-up replacement |
| Record | One hidden place: the original, the mock, the paragraph and the position |
| Case | The program's encrypted folder for one document: original, records, review, spellings |
