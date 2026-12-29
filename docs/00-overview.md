# Overview

## Who it is for

A translator of legal and personal documents. They use technology cautiously and do most of the work by hand. Documents are usually 4–5 pages, sometimes hundreds. Confidential material must not be sent to cloud services; anonymised material may be.

## Path of a document

```
Word / PDF
   │  1. Reading       → a single document model (paragraphs, tables, styles)
   │  2. Marking       → rules + local model, page by page
   │  3. Consolidation → one list of data for the whole document
   │  4. Review        → the person looks at the highlighting and corrects it
   │  5. Replacement   → mocks; check that no originals are left in the file
   ▼
document with mocks.docx ──► translation in an external service ──► translation.docx
                                                                          │
   ┌──────────────────────────────────────────────────────────────────────┘
   │  6. Mock search   → allowing for cases, transliteration, date and number formats
   │  7. Spelling      → how the real data is written in the target language; the person confirms
   │  8. Assembly      → translated text into the formatting of the original
   ▼
finished translation.docx
```

## Main decisions

- **One file instead of two.** Pages without personal data are marked in the program, but the document is not split: the AI translator sees the whole context, and the page order cannot break.
- **"Multi-agent" means steps with verifiable input and output.** There is one model; it works in steps 2 and 7. Code does the rest.
- **The original serves as the frame.** Formatting is taken from it, not from the file returned by the external service.

## Glossary

| Word | Meaning |
|---|---|
| Finding | A place in the text with confidential data |
| Record | One person, address, number, etc.; it can have many findings in different grammatical cases |
| Mock | A made-up replacement |
| Case | The program's folder for one document: original, records, mocks, state |
