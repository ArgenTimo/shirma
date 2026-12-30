# Testing

| Set | Contents | Location |
|---|---|---|
| Synthetic | `corpus.json` (working set) and `control.json` (control set): a made-up document per language with labelled answers; a contract as PDF and as a scan | `tests/fixtures/synthetic` |
| Policy | `policy.json` (13 documents: diploma, transcript, diary, court, bank, medical and others) `holdout.json` (10, written after the rules and first run without tuning) and `fresh.json` (10 more kinds, some as a scan gives them: broken lines, capitals only, a table in one line; the rules were repaired after its first run), marked by the table in the [requirements](01-requirements.md) | `tests/fixtures/synthetic` |
| Private | The owner's samples | local only, `SHIRMA_PRIVATE_SAMPLES` |

A tricky set (names that are ordinary words, instructions for the model inside the text) is not made yet.

## Invented documents with the truth

`tests/tools/corpus` draws thirteen invented documents (letterhead in two languages, work diary, bilingual certificate of a trade, its list of subjects with and without a grid, licence, contract, medical certificate, court ruling in Ukrainian, Italian extract, English agreement, two papers on one sheet, report) and writes down what stands where: rows, tables, stamps, signatures, handwriting, confidential values, and words that must not be hidden. Each comes as

| File | What it is |
|---|---|
| `digital.pdf`, `office.pdf` | printed by a browser and by LibreOffice |
| `scan200.pdf`, `scan300.pdf`, `sideways.pdf` | flatbed scans: tilt, grain, the other side shining through; one laid sideways |
| `phone.pdf`, `rough.pdf`, `page.jpg` | photos: perspective, shadow, curved and folded sheet, strong compression |
| `garbage.pdf` | a scan with a hidden text layer of rubbish |
| `mixed.pdf` | a digital page with a logo and a photo of a page, then digital pages |
| `page.png`, `source.docx` | a plain picture; the Word source |

```
pip install -r tests/tools/requirements.txt         # in a virtual environment outside the repository
HAND_FONT=Caveat.ttf python -m corpus.make <corpus>  # from tests/tools; Chrome, LibreOffice, Liberation fonts; Caveat is OFL
SHIRMA_PDFIUM=… run_all.sh <shirma-cli> <corpus> <out> [document|variant …]
python hide_all.py <shirma-cli> <corpus> <out> [document …]
```

`run_all.sh` makes the Word files, renders them, and prints a table: letter errors, lost and invented text, glued and split words, lines torn apart or mixed with a neighbour, wrong numbers, order, tables (share of right neighbour relations between cells), wrong sizes, stamps and signatures present as pictures at their place, number and size of pages, likeness of the page. Next to each Word file: a `.json` with examples and a `.png` with the source above and the result below. Look at the picture: a number can be good on a page that is not.

`hide_all.py` hides `source.docx` with the real model and counts secret words that stayed and ordinary words that were changed, then restores from the unchanged file (text and formatting must equal the original) and from a rewritten one.

Four more in `corpus/holdout.py` (journal in two columns, coloured table, invoice, form with boxes) are for control and are made only when named. Six files of the set with their truth are in `tests/fixtures/corpus` (`run_all.sh` takes that folder as the corpus); the rest is made on demand.

Limits: the handwriting is a font, stamps are drawn, and photos are made by calculation. Real papers are worse.

## On every push (`ci` workflow)

`cargo test` on Ubuntu 24.04 and Windows Server 2022, formatting and clippy on Linux. The window crate is not part of the default build, so it is not covered here. The tests check, among other things:

- **Rules.** Every exact number of the set is hidden; no digit survives except structure and laws.
- **No leak.** After hiding, nothing of the original is left in any part of a test file or in part names.
- **Round trip.** Hide → restore without translation → the original text, on both sets.
- **Changed translation.** Another transliteration, date and number formats, grammatical cases, merged and lost paragraphs: each is corrected or shown.
- **The journey.** The commands of the window with a stand-in for the model.
- **Changes on the page.** Every action on every thing of a document with tables, joined cells, stamps, page breaks and sections: whatever was not touched stays the same byte for byte, and Word's rules hold. Undo and redo over a restart; a name corrected on the page is hidden and comes back.
- **Changes in Word.** Damaged, half-written, empty and locked files never replace the document; doubts follow their paragraphs; the way back; a restart in the middle; on Windows a file held as Word holds it.
- **Updates.** Only a signed newer release is accepted, every byte of the installer is checked.

## By hand

- **Recall by language.** `shirma-cli bench <set.json>` with the real model. A finding counts only if all its letters and digits are hidden. Results are in [Models](12-models.md).
- **Word's own rules.** `tests/tools/word_check` runs Microsoft's `OpenXmlValidator` (Office 2019 and Microsoft 365) over any DOCX files: `dotnet run --project tests/tools/word_check -- *.docx`. New documents must have no remarks; a file with mocks and a finished translation of a Word file, no more than their source. It checks the markup, not how Word lays out a page.
- **Windows.** The `windows-check` workflow on Windows Server 2025 without a graphics card, user folders with a Cyrillic name and a space: silent installation of an earlier version, the update button, then, with outgoing connections blocked by the firewall, a PDF there and back and a scan. The file with mocks stands in for a translation.

## Not automated yet

- The invented documents are run by hand, not in CI.
- Killing the process halfway. Resuming is not built.
- Recall as a gate for a release.

## Before release 1.0

A clean Windows 11: installation by double click without the internet, shortcut, full path, update from the previous version with cases preserved, uninstallation. Then the same on the target laptop, measuring time per page, memory and noise. *Not done yet.*
