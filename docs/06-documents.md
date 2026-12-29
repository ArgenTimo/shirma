# Document formats

## DOCX

Our own XML handling on top of `zip` and `quick-xml`. Libraries that read a file into their own model and write it anew lose unfamiliar markup, so they are not suitable for editing.

Covered by tests: a word cut into pieces, table cells, text boxes, tracked changes, fields, automatic numbering. A damaged file or unknown markup is refused, not opened as an empty document.

Old `.doc` files are not opened: the program asks the user to save the file in Word as `.docx`. Whether to convert them automatically is an [open question](13-open-questions.md).

## PDF with a text layer

1. PDFium provides characters with coordinates, font and size, as well as lines and pictures.
2. Characters are assembled into lines, lines into paragraphs and columns, by distances, without a layout model.
3. Tables: by ruling lines if there are any; without lines, by alignment.
4. A DOCX is created with the page size, margins, fonts, alignment and tables. Page numbers are removed and set as automatic numbering; a first line repeated on every page (from three pages) becomes the header. Other headers and footers stay as ordinary text.

A picture in the text becomes the note `[изображение]`. Form fields and annotations become ordinary text; an empty line for filling in becomes underscores. A table cut by the end of a page is joined back together.

A scan, a page covered by a picture, hidden text or a broken text layer: the page is read by recognition, see below. If recognition cannot run, the program does not accept the file and names the page numbers. A PDF with a password or with more than 2000 pages is refused with an explanation.

Known limit: if a column continues on the next page, its tail becomes an ordinary paragraph.

The goal is an editable Word file that resembles the original, not an exact copy made of floating frames: frames are impossible to edit, and a translation does not fit in them.

## Scanned PDF

Page → 200 dpi picture → quarter-turn rotation and deskewing → table lines → line detection (PP-OCRv6_small_det) → reading (cyrillic_PP-OCRv5_mobile_rec; Latin script and long numbers are read by latin_PP-OCRv5_mobile_rec) → the same steps as for PDF with text. The code is in `ocr.rs`.

The choice of models is explained in [ADR-006](adr/README.md). Long numbers are read at several widths, and an IBAN with a correct checksum wins. On a Cyrillic page, an uncertain line is read without Latin letters.

The program reminds the person to compare digits and names with the original. A page read with a confidence below 0.9 must be read and confirmed before saving. If the whole scan is almost unreadable, it asks to scan the document again. Individual doubtful words are not shown next to the scan.

Stamps, signatures and handwritten text are not recognised.

## Quality measure

Letter errors were counted by hand-run scripts on synthetic pages, see the [roadmap](10-roadmap.md). An automatic comparison of the DOCX with the source page does not exist yet.
