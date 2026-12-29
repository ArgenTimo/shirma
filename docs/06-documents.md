# Document formats

## DOCX

Our own XML handling on top of `zip` and `quick-xml`. Libraries that read a file into their own model and write it anew lose unfamiliar markup, so they are not suitable for editing.

Mandatory cases: a word cut into pieces; merged cells; nested tables; text boxes; tracked changes; fields; automatic numbering; forms with underscores and captions under the line.

Old `.doc` files are converted by an installed Word (COM automation) or LibreOffice. If neither is present, the program asks the user to save as `.docx`.

## PDF with a text layer

1. PDFium provides characters with coordinates, font and size, as well as lines and pictures.
2. Characters are assembled into lines, lines into paragraphs and columns, by distances, without a layout model.
3. Tables: by ruling lines if there are any; without lines, by alignment.
4. A DOCX is created with the page size, margins, fonts, alignment, tables, headers and footers.

A picture in the text becomes the note "[image]". A table cut by the end of a page is joined back together.

A scan, a picture or a broken text layer: the page is read by recognition, see below. If recognition fails, the program does not accept the file and names the page numbers.

Known limit: if a column continues on the next page, its tail becomes an ordinary paragraph.

The goal is an editable Word file that resembles the original, not an exact copy made of floating frames: frames are impossible to edit, and a translation does not fit in them.

## Scanned PDF

Page → 200 dpi picture → quarter-turn rotation and deskewing → table lines → line detection (PP-OCRv6_small_det) → reading (cyrillic_PP-OCRv5_mobile_rec; Latin script and long numbers are read by latin_PP-OCRv5_mobile_rec) → the same steps as for PDF with text. The code is in `ocr.rs`.

IBAN is verified by its checksum. On a Cyrillic page, an uncertain line is reread without Latin letters. The program reminds the person to check digits and names against the original; it does not yet show individual doubtful words next to the scan.

Stamps, signatures and handwritten text are not recognised.

## Quality measure

Document → DOCX → picture is compared with the source page; lost characters, reading order and table cells are counted separately.
