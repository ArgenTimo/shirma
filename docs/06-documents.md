# Document formats

## DOCX

Our own XML handling on top of `zip` and `quick-xml`. Libraries that read a file into their own model and write it anew lose unfamiliar markup, so they are not suitable for editing.

What must be equal in the original and the finished translation: every part of the file byte for byte, except the text itself, the proofing language, known words of automatic numbering, runs added for words in another order, and exact row heights that would cut the text. The file for the AI is simpler than the original: text is taken out of content controls, smart tags, links and tracked insertions, because scripts of AIs do not see it there; all of this is in the finished document again. Formulas are never changed. Pictures are replaced by a grey dot in the file for the AI and come back with the original, whatever the AI does with the dots; text inside a picture is not translated.

Covered by tests: a word cut into pieces, table cells, text boxes, tracked changes, fields, automatic numbering. A damaged file or unknown markup is refused, not opened as an empty document.

Old `.doc` files are not opened: the program asks the user to save the file in Word as `.docx`. Whether to convert them automatically is an [open question](13-open-questions.md).

## PDF with a text layer

1. PDFium gives characters with place, font, size and colour, lines, coloured backgrounds, pictures and drawings. Text that a person does not see (transparent, painted over, outside the page) is left out; text under a transparent stamp stays.
2. Characters become lines, lines become paragraphs and columns, by distances, without a layout model. Tags of the file say which cell a word is in, if they agree with the page.
3. Tables come from ruling lines, from rows of a colour, or from alignment. Lines to write on are not a table.
4. A picture keeps its own pixels; a stamp, a signature or a drawing is rendered with a transparent background and stands where it stood.
5. `blocks` writes a new DOCX: pages of the same size and margins, sections, headers and footers, page number fields, tab stops, borders, shading.

**Looks like the original.** Fonts are replaced by those Windows has (`fonts`). The widths of letters in the file are compared with the widths of the replacement (`widths`), and the difference goes to the scale and spacing of the text, so lines break where they did. A page of the PDF is a page of the document. On a full page the room between paragraphs shrinks by a few points, because Word may need a line more than the source.

**Opens in Word.** Word refuses or repairs what LibreOffice forgives. `word_rules.rs` checks in the tests what Word demands: the order of elements, numbers of drawings, links between parts, cells of a row against the columns, a paragraph at the end of a cell. Within the limits of Word a table has 63 columns and a sheet 22 inches; a larger sheet becomes smaller as a whole. The same files pass `OpenXmlValidator` of Microsoft's Open XML SDK. It needs .NET, so it is run by hand, see [testing](09-testing.md). A line of exact height is never lower than 0.9 of the size of its letters, and a full page keeps room for half a point a row and one hundredth of the height of the lines, by which Word may set it higher than we count.

**Which source a page is read from.** One, never a mixture:

| Page | Source |
|---|---|
| Reliable text | the text of the file |
| A scan, also with a hidden text layer of another program | recognition; the hidden layer is kept only for comparison |
| Text with wrong or unknown letters | recognition |
| Reliable text and a picture that looks like a scan or a screenshot | the text of the file, and recognition for the picture. A diagram, or a picture with little text, stays a picture: the text in it cannot be hidden |

Every paragraph of the new document remembers the page it was read from (`blocks::Origin`), and whether a letter in it was shaky, dropped, or cut out as a picture. A person is asked to check exactly those paragraphs. The whole page is asked when the average confidence of its letters is below 0.9, or when more than three paragraphs are doubtful and hold over half of the text; the same goes for a picture inside an ordinary page. A row that stayed a picture marks no paragraph: the note about pictures covers it. The doubt is saved with the page; a page saved before that is asked whole, as it was then.

If recognition cannot run, the program does not accept a scan and names the page numbers. A PDF with a password or with more than 2000 pages is refused with an explanation.

Known limits:

- a column that continues on the next page becomes an ordinary paragraph there; columns are a table of one row, not columns of Word;
- formulas and charts drawn with letters fall apart into words;
- text cut off by a clipping path is treated as visible;
- dashed borders become solid.

The goal is an editable Word file that resembles the original, not an exact copy made of floating frames: frames are impossible to edit, and a translation does not fit in them. Only stamps, drawings and text up the edge of the sheet float.

## Scans, photos and pictures

A scanned page of a PDF, a photo from a phone or a multi-page TIFF take the same way. One sheet becomes one Word page of the same size: text as text, tables as tables, everything else as a picture at its place. The rule behind it all: a letter comes only from the pixels of a known row, and what cannot be read is cut out as a picture. Nothing is guessed, nothing disappears silently.

| Step | What happens | Code |
|---|---|---|
| File | jpg, png, tif, bmp, webp up to 20 000 points a side; turned as the camera says; one page for each picture | `scan.rs` |
| Sheet | In a photo the sheet is found by its edges, cut out along its four corners and lit evenly. When the edges are unclear, the picture stays whole | `scan.rs` |
| Position | Quarter turns are tried until rows become legible | `ocr.rs` |
| Flattening | The slant of rows, of pieces of long rows and of ruled lines gives one smooth surface; left and right edges of rows show what is upright | `ocr.rs`, `Bend` |
| Ground | Painted cells and headings become white and their white letters black; the colours come back in Word | `scan_ink::fills` |
| Rules | Long thin strokes are found. Those that meet form tables, so do rules of one length with columns of text between them, the others are lines of a form. They are wiped off before reading. A stroke that belongs to neither stays a part of the picture | `scan_ink.rs`, `scan_page::grids` |
| Colour | Blue and other coloured ink is separated from black, so print under a stamp is read without the stamp | `scan_ink::Paint` |
| Rows | PP-OCRv6_small_det finds rows; rows are cut at the borders of cells and at the fold of a booklet, doubles are removed. Rows that a stamp tied into one large box are searched for again, a number cut at a digit is joined, a dash alone in its cell is known by its shape. From here on a row is never mixed with another | `ocr.rs`, `areas` |
| Letters | PP-OCRv6_small_rec_cyrillic reads every row, the medium model reads doubtful rows, unsure digits and handwriting again. Where the two see different digits the word stays a picture; Latin script and long numbers go to latin_PP-OCRv5_mobile_rec | `ocr.rs`, `row` |
| Choice | Print needs less confidence, a coloured pen much more. A letter alone in its cell is explained by its column: grades are Latin capitals, «з» among numbers is 3. A number with a dropped digit beside it, or cut off under a stamp, is a picture as a whole. Rows below the limit, seals (PP-DocLayoutV4) and signatures are not text | `ocr::printed`, `scan_regions.rs` |
| Pictures | The ink that was not read is cut out on a transparent background and lies behind the text. A picture alone in a cell of a table stands inside the cell, so it cannot slip into the next row | `scan_ink::Rest` |
| Layout | Sizes come from the known widths of letters and are rounded to a few values for the page; bold is judged by the amount of ink; paragraphs break their lines as on the sheet, and a line that ends although the next word had room ends its paragraph; a line to fill in is an underlined tab | `scan_page.rs` |

`layout.onnx` (seals and logos) and `letters-medium.onnx` (second reading) are optional: without them the page is read a little worse. Without `letters-small.onnx` the earlier `letters.onnx` is used. The choice of models is explained in [12-models](12-models.md) and [ADR-006](adr/README.md).

`shirma-cli pdf <file> <out.docx>` converts a PDF or a picture; `tests/tools` compares the result with the truth.

The program reminds the person to compare digits and names with the original. The doubtful paragraphs, or the whole page when its confidence is below 0.9, must be read and confirmed before saving.

Known limits:

- Real cursive handwriting stays a picture. Clear handwriting in block letters may become text.
- Names covered by the words of a stamp may lose letters; the picture of the stamp shows them.
- Fonts are only told apart as with and without serifs. Painted grounds are kept in cells of tables with borders only.
- A decimal point that the reader drops leaves two numbers («11 20») without a mark.
- In blurred photos small print and pale lines may stay pictures.
- HEIC photos are not accepted.

## Quality measure

Letter errors were counted by hand-run scripts on synthetic pages, see the [roadmap](10-roadmap.md). An automatic comparison of the DOCX with the source page does not exist yet.

## A document changed in Word

`rework.rs` and the commands `rework*` of the desk. Everything here serves one rule: a good document is replaced only by a file that has been read to the end.

- **The working copy** is an ordinary .docx with the corrections made so far, in the folder `word` of the case, inside the private folder of the program and never in "Documents" or a cloud. It is not encrypted, because Word has to read it. Its name says that it holds real data. It is removed when the changes are taken or cancelled, when the document is deleted, and at the next start if Word still held it.
- **Whole and free.** `reworked` is asked once a second. `ready` means: the content differs from what was given, no lock file of Word (`~$…`) or LibreOffice (`.~lock…#`) lies beside it, the file can be opened for this program alone, and its time and size were the same at the question before. A lock file left by a crash stops only the automatic way; the button works as soon as the file is free.
- **Taking it.** The file goes through `Package::read` like any document: macros, templates and the size limits are treated the same, and what is stored is the package written back after that. Hiding cleans it again by the list of allowed parts. A file without text, with a password or damaged is refused.
- **One write.** The new text is stored under a name of its own (`Case.own`), then the case turns to it. A stop at any moment leaves either the old document or the new one, never the marks of one with the text of the other.
- **The way back.** Until the search begins the first conversion stays with its corrections and doubts (`Case.first`).
- **Doubts and pages.** Paragraphs of both texts are matched by their words. A doubt goes with its paragraph, also when that was moved; a paragraph changed in its place keeps the doubt; where several took the place of several, all of them get it. The beginnings of pages move in the same way.

`ui/sheets.js` draws such a file too. Word puts formatting into styles, wraps text in links, fields and tracked changes, and counts places from the margins; `plainly` turns this into the direct formatting that the program itself writes. Not drawn: several columns, conditional formatting of table styles, footnotes, shapes other than frames with text, old VML pictures. They are missing only in this picture, not in the document.
