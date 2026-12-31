# Hard pages

How the program converts pages made of more than text and tables: certificates, drawings, charts, circular text, forms turned upside down. The yardstick is an invented file of nine such pages, called "the hard file" here. The document began as a plan. The sections about regions, tasks and risks still read like one; where they differ from [What the program does now](#what-the-program-does-now), that section is right.

Status of every claim: **measured** (an experiment of 30.12.2026, listed at the end), **from the code**, or **assumed**. No file was opened in real Word. Word was represented by Microsoft's Open XML validator and LibreOffice 24.2, and they are not enough: see [Before the builders start](#before-the-builders-start).

## Decisions

1. **One PDF page is one Word page of the same size.** Nothing on a page may push the next one.
2. **An ordinary page takes the road of today, byte for byte.** Only a page with a sign of trouble goes through the new code.
3. **A page is cut into regions**: flow, table, turned, comb, scene. Each is built by its own code.
4. **A scene is a picture without letters, and text boxes over it.** The picture is PNG as today; SVG is a later improvement; EMF is rejected.
5. **Text boxes and the picture are anchored to the page one by one**, not joined in a group.
6. **Text on a circle is one text box with a WordArt path**, one paragraph for the whole phrase. Never one box per letter.
7. **The translator gets the text of scenes as ordinary paragraphs**, without boxes. The boxes come back from the original.
8. **No model decides anything on a page with a text layer.** Geometry is enough and costs little.

This softens the rule of [06-documents](06-documents.md) that only stamps, drawings and text up the edge float. The rule stays for ordinary pages. The change is proposed as ADR-008.

## Safety first

A new way to place text is a new way to leak it. These rules come before any layout work, and each needs a test.

| Rule | Why | Test |
|---|---|---|
| A phrase is one paragraph in reading order, whatever its shape | The search reads paragraphs. In the prototype every letter of a round stamp became its own paragraph, and no search can find a name there | Names on an arc, in a comb and at a slant are found and hidden |
| Letters are never spaced out with blanks | **Measured:** with the full name known from another paragraph, `P E T R O V` was neither replaced nor reported as a leak; the same with one letter to a paragraph. The unspaced `PETROV` was reported | The text of a comb paragraph is `PETROV` |
| A picture of a scene holds no letters that are also text | After restoring, the picture would still show the source text | Render the picture of a scene: no ink where only letters stood |
| Letters that exist only as outlines or pixels stay a picture, and the page is marked for the person | They cannot be hidden or translated. The file for the translator holds a grey dot instead of every picture, so they do not leak | Outlined words: marked, not typed |
| No text twice: no `mc:Fallback` with a copy, no text in `descr`, `title` or `name` | A second copy is easily forgotten when hiding | Count of letters in the package is the count on the page |
| **Every visible letter of the page is in exactly one paragraph or in a marked picture** | Regions are handed from one module to another, and a letter lost between them is silent | A sum over the page, checked at run time, not only in tests |

**The converter had this gap before.** It turned the comb of page 7 into a table with one letter in a cell; the hiding step replaced nothing there and the check for leaks stayed silent. `comb.rs` is the guard, for ordinary documents too: a row of four or more single letters is read as one word by the check for leaks, and is shown to the person.

If the last check fails, the page is built by the road of today and marked. No document text goes to logs or errors.

### The file for the translator

Scripts of AIs read only paragraphs of the body. **Measured:** `python-docx` sees 0 letters of a document made of text boxes, and all 23 002 when the same paragraphs stand in the body.

- `sanitize` moves the paragraphs of every text box into the body, right after the paragraph that holds the anchor, in the order in which `Package::paragraphs` counts them. The boxes and pictures of the scene are left out.
- `restore` takes the boxes from the original, as it does with every other frame (ADR-005), and puts the translated paragraphs into them.
- **Measured:** the present `restore` took such a file, and all 2346 boxes got their text back. The text had not been translated, so this proves the plumbing and not the alignment of a real translation. Short captions ("1", "2", "A") are the risk: `align` needs a hint that they belong to one scene.
- An SVG must lose its `svgBlip` reference in this file. Today the reference stays and points to the grey PNG dot; the validator accepts it, Word was not asked.
- At the return the window draws the finished file, not the translator's (`desk/finished.rs`). `restore` says from which paragraphs of the translation every finished paragraph comes, and the places of the table are counted from one text to the other. Saving writes the very file that was drawn.

## Road of a page

```
PDFium, one thread: letters with angles, lines, fills, art
        |
   sign of trouble? --no--> layout as today
        |yes
   regions::plan   cut the page, name the kind of every region
        |
   flow   table   turned   comb   scene        pure functions, no PDFium
        |
   check   letters all there? does it fit? --no--> the next simpler way
        |
   blocks::write
```

### Signs of trouble

Any one is enough. The limits are first guesses, to be set on the thirteen documents of the corpus, none of which may change its road:

- a curved chain of four letters or more;
- more than 8 pieces of turned text outside the cells of a table (today they are poured into one paragraph);
- text turned by 180 degrees, or slanted by more than 3 degrees;
- a drawing with words inside that covers more than a tenth of the sheet;
- a row of equal boxes with one letter in each.

### Cutting

1. Take out what lies over the page: watermark, border, stamps, slanted notes. A border is a drawing that touches three or four edges of the sheet with a large empty middle. A stamp is a closed outline with slanted or curved text in it. They become scenes of their own, and what lies under them is cut as if they were not there.
2. Tables: `layout::grids` and `open_tables`, as now. A grid is a table if most of its cells hold upright or quarter-turned text and few drawings cross its lines. Otherwise (Gantt chart, crossword, map of cells) it is a scene.
3. The rest is cut at white gaps in turn, down and across, as `layout::region` does with `bands` and `gutters`. A frame closes a region.
4. In each piece the directions of letters are counted. Nine tenths at 90, 180 or 270 degrees: turned. Several directions, or curves, or words between strokes: scene. Otherwise flow.
5. Unclear is a scene. It is the kind that cannot come out unlike the original.

A layout model could give a second opinion on unclear regions. It is not planned: `layout.onnx` knows seals and figures, but the hard cases here (which words belong to a drawing) are answered by the strokes in the file.

## Kinds of regions

**Flow.** `layout::region` with a narrower `Zone`. Columns around a round figure: `gutters` finds the columns, the figure is a scene over them, and lines that go around it keep their breaks and indents one by one.

**Table.** As now, with nested tables (`fill_cell`). New: the diagonal header cell. It is one cell with `w:tl2br` and two paragraphs, right-aligned and left-aligned. Small drawings in cells (sparklines, quarter circles, hatching) stay pictures.

**Turned.** The letters, lines and fills of the region are turned upright around its corner, laid out by the usual code, and put back:

| Angle | How it goes back | Why |
|---|---|---|
| 90, 270, table | A table on the page (`Table::on_page`) with rows and columns exchanged and `Cell::turn` | Measured: right in LibreOffice, also inside a text box |
| 90, 270, lines of text | A text box with `vert="vert"` or `vert="vert270"` | Measured: right |
| 180 | One caption: letters that fill a box (`textPlain`), turned by 180 degrees; LibreOffice turns it too. A block with several paragraphs or a table: a text box with `rot="10800000"` that holds **all** of it, pictures and codes as inline pictures turned the other way. LibreOffice shows the whole block upright, never a mixture. Word is expected to turn it: **to be checked** |

A nested table inside a `vert270` box made LibreOffice hang (stopped after 20 and 100 seconds). This combination is never written.

**Comb.** One paragraph with the plain word, in a fixed-width font, with letter spacing equal to the step of the comb minus the width of a letter; the boxes are the picture under it. A replacement or a translation of another length still stands one letter to a box. If it is longer than the comb, the spacing shrinks. Empty boxes between two words become the number of spaces that reaches the next word, one at least.

**Scene.** `pdf::art` already renders a drawing without text. The words become text boxes:

- words of one line and one angle are one box; lines of one caption are one paragraph, joined by the distance between lines;
- a slanted text fills its box (`textPlain`, `Frame::filled`): the box is as large as the letters themselves, so its places and sizes are right in LibreOffice too, which slants no other kind of text; **how Word measures the height of such letters is to be checked**. Between 45 and 135 degrees Word counts the place of a box with width and height exchanged, so there the text runs along the side of a box (`vert`) that is turned by the rest; LibreOffice shows it on its side;
- the font size may fall to 70 % for a longer translation; below that the box grows and the place is marked;
- handwriting fonts of the file become a handwriting font of Windows (`fonts`).

**Curves.** `curve::chains` joins letters that follow each other in the file, each a little further and a little turned, and fits a circle. **Measured** with a prototype: 29 of the 30 curved chains in the hard file lie on a circle within 0.1 point. The 30th is the spiral, 490 letters.

| Curve | Result |
|---|---|
| Circle, letters with their heads outwards | `textArchUp` |
| Circle, heads inwards | `textArchDown` |
| More than about 300 degrees | `textCircle` |
| Spiral or another curve | The text as one ordinary paragraph in a box over the place, marked. The curve itself is not imitated |

Spaces are lost in such chains when they are not in the file, so the gaps between letters along the arc decide where a word ends. Paths with the default angles were tested; the angles of a real arc (`adj`) were not.

**Formulas.** OMML only when every sign finds its place in a known structure: fraction, root, index, sum, integral, matrix, cases. **Measured:** all of these but the integral and separate indexes were written by hand, are valid, and LibreOffice draws them well. `Package::paragraphs` reads `m:t`, and hiding replaced a word in it. Anything unsure is a scene. A listing of code is flow in a fixed-width font, its line numbers a column of a table.

## The nine pages

| Page | What is hard | Way | Exists today |
|---|---|---|---|
| 1 Certificate | Border, faint curves, emblem | One picture behind the text | `gather`, `art` |
| | Fields on dotted lines with tiny captions | Flow | `sort_out` (blanks to write on) |
| | Comb fields, tick boxes | Comb; flow | `tick_box`; comb is new |
| | Diagonal header, vertical headers | Table | `Cell::turn`; diagonal is new |
| | Round stamps, slanted stamp, microtext up the edges | Scene; turned | `sideways` for the edges |
| 2 Contract | Three columns around a circle, line numbers | Flow and a scene over it | `gutters`, `columns` |
| | Glossary on its side | Turned table | new |
| | Notes at 90 degrees with an arrow | Scene | new |
| 3 Big sheet | Wide table, small charts in cells | Table | `grids`, `fill_cell` |
| | Bar chart, flow diagram, stamp | Scene | `art` for the strokes |
| 4 Drawing | Views, callouts, dimensions | Scene | `art` for the strokes |
| | Parts list, title block, side strip | Table | `grids`, `Cell::turn` |
| | Title box upside down | Turned 180 | new |
| 5 Scheme | Flow chart, terminal strip with 45 degree labels | Scene | `art` |
| | Formulas | OMML or scene | new |
| | Code listing, truth table | Flow; table | `region`, `grids` |
| 6 Charts | Rings, radar, nomogram, Gantt chart | Scene | `art` |
| 7 Forms | Comb fields | Comb | new |
| | Tables three levels deep | Table | `fill_cell` |
| | Map of 100 cells, small chart | Scene inside a cell, else over the table | new |
| | Words struck out and written in | Flow with strikethrough | to be checked |
| | Counterfoil upside down, slip on its side | Turned 180, turned 270 | new |
| 8 Stained scan | Table typed with `+---+` | Grid from the typed signs, then the usual table | `scan_page::grids` knows only drawn lines |
| | Notes, stamp, ring of coffee | As now | `scan_ink`, `scan_regions` |
| 9 Labels | Spiral | Paragraph over its place, marked | new |
| | Text on four sides, round badges | Turned and scene | new |
| | Errata table, two columns, large first letter | Table, flow | mostly; the large letter to be checked |
| | Crossword | Scene, one box per letter: **not** a comb, because words cross | new |

The crossword breaks the first safety rule: its answers are single letters. It is therefore marked for the person.

## Checking the result

There is no renderer of Word on the user's computer. What we have:

| Means | Where | What it can tell |
|---|---|---|
| Arithmetic on our own layout | In the program, always | All letters present; lines × height fit the region; the width of every box is enough (`widths`); no two boxes over each other that were not so in the source |
| `ui/sheets.js` in the window | In the program, later | A picture close to Word for the subset we write. It breaks lines by the rules of the browser, so it may warn but not decide |
| LibreOffice and comparison by regions | Development only | Ink compared region by region at 96 dpi. A turned block with a table is shown upright, a word steeper than 45 degrees on its side |
| The validator | Development only | Whether Word will accept the file, not how it looks |

So the program decides by arithmetic. The ladder for one region, each step tried once:

1. its own way (flow, table, turned, comb, formula);
2. text boxes, one per line, over the picture of its strokes;
3. a picture with its text beneath in reading order, marked.

A region never goes back up, so the work is bounded: three attempts at most.

**Keeping one page one page.** Pictures and boxes anchored to the page do not push anything. **Measured:** all nine pages as pictures with 2346 boxes stay nine pages in LibreOffice, and a box with 30 lines too many is cut off without a second page. The body of a mixed page is made to fit by `slack` and `tighten`; if our estimate still says it is too high, its last regions become boxes. After translation the text may be longer: see "A longer translation" below.

## Order, time and heat

**Measured**, today's converter, one page at a time, on a busy development computer:

| Page | Processor time | Memory |
|---|---|---|
| 1 | 3.7 s | 456 MB |
| 2 to 7 and 9 | 1.4 to 1.9 s each | 375 to 389 MB |
| 8, the scan | 58.8 s | 1193 MB |

Each figure includes starting the program. **Recognition of the one scan is about four fifths of all the work.** Pages with a text layer are cheap, and the new steps are arithmetic on a few thousand letters. So:

- PDFium stays on one thread (`ONE_AT_A_TIME`). It reads all facts of a page once; regions never call it.
- Regions are pure functions `facts -> blocks`. That makes them independent to write and test. Running them at the same time is **not** worth it at first: measure, and only then use `speed::threads(2)`.
- Recognition and the search model never run together, as now. `speed::step` is called between regions, so the three speeds hold.
- Budget: the new road may add 0.5 s of processor time and 50 MB a page. A page over 5000 letters in scenes, or 1000 boxes, goes to step 3 of the ladder for its largest scene.
- Opening matters too: LibreOffice took 51 s for the prototype with 2346 separate boxes and did not finish in 100 s with the same boxes in groups. Joining captions into paragraphs is therefore not cosmetic. The aim is under 150 boxes a page.

## Tasks

One preparing commit, then ten tasks. A file has one owner at a time.

**H0. Frame (one person, first).** Types below, empty modules, `regions::plan` that always answers "as today". All tests stay green. It is short, and it is what lets the others work apart.

```rust
// pdf.rs: every letter that is not upright, in the order of the file. `Page::aside` stays for the road of today.
pub(crate) struct Loose { pub ch: char, pub at: [f32; 2], pub angle: f32, pub width: f32, pub style: Style, pub gap: bool, pub order: u32 }
// Page { …, #[serde(default)] pub(crate) loose: Vec<Loose> }

// blocks.rs
pub(crate) enum Path { Straight, ArchUp { from: f32, sweep: f32 }, ArchDown { from: f32, sweep: f32 }, Circle { from: f32 } }
pub(crate) struct Frame { pub rect: Rect, pub angle: f32, pub turn: Turn, pub path: Path, pub blocks: Vec<Block> }
// Block { …, Frame(Frame) };  the letter spacing of a comb is `Style::spacing`, which exists

// regions.rs
pub(crate) enum Kind { Flow, Table, Turned(u16), Comb, Scene }
pub(crate) struct Region { pub kind: Kind, pub rect: Rect, pub glyphs: Vec<usize>, pub loose: Vec<usize>, pub art: Vec<usize>, pub lines: Vec<usize>, pub fills: Vec<usize> }
pub(crate) fn plan(page: &Page) -> Option<Vec<Region>>;   // None: the road of today
// Every builder: fn build(page: &Page, region: &Region) -> Option<Vec<Block>>;   None: the next step of the ladder
```

| Task | Files | Delivers | Test | Needs |
|---|---|---|---|---|
| H1 Letters with angles | `pdf.rs` | `Page::loose` filled; art and `aside` unchanged | Counts per angle on an invented page; saved pages of older versions still open | H0 |
| H2 Frames in Word | `blocks.rs`, `word_rules.rs`, `ui/sheets.js` | Writing `Frame`: straight, turned, on a path; diagonal cell | Order of elements, one copy of the text, validator, drawn in the window | H0 |
| H3 File for the translator | `sanitize.rs`, `restore.rs`, `align.rs` | Paragraphs of boxes in the body and back; `svgBlip` removed | Round trip with changed, missing and joined captions; `python-docx` sees all text | H0; a prototype file until H2 |
| H4 Curves | new `curve.rs` | Chains, words, circle; the spiral as a chain without a circle | Made arcs, both directions, stamp with two arcs, spiral | H0; own test data until H1 |
| H5 Cutting | new `regions.rs`, the one call in `layout.rs` | Signs of trouble, regions, sum of letters | Corpus documents keep today's road; each hard page gives the expected kinds | H1, H4 |
| H6 Turned blocks | new `turned.rs` | 90, 180, 270 through the usual layout and back | A table laid out upright and turned gives the same cells | H1, H2 |
| H7 Scenes | new `scene.rs` | Picture and captions, slanted boxes, stamps | Words of a chart are whole phrases; under 150 boxes | H1, H2, H4 |
| H8 Combs | `hide.rs` (guard, first), new `comb.rs` | Rows of single letters checked for leaks; comb found and written as one word | A name in a comb is found, hidden and restored | Guard: nothing. The rest: H1, H2 |
| H9 Check and ladder | new `check.rs`, new `tests/tools/regions.py` | Arithmetic check in the program; comparison by regions for development | A box too small and a lost letter are both noticed | H2, H5 |
| H10 Typed tables | `scan_page.rs` | Grid from `+`, `-` and the upright bar | Page like number 8, with misread signs | nothing |

**H10 as built.** The signs of a typed table are mostly not read at all: on page 8 every one of them came as a piece of a picture. So `scan_page::typed` looks at the ink of those pictures as well as at letters: dashes in a row, crosses one under another, strokes between them. First the page must be typed, that is, its letters stand in equal steps. The limits lie between the typed pages (deviation of the step at most 0.017) and the scans of the corpus (at least 0.053). A table needs two rules of equal length, two columns, and crosses at six of ten corners; anything less stays as before. Lines without a rule between them are rows without a border. The signs are taken out of the pictures; what else is in them (a word nobody could read) stays at its place in the cell, and the text of that cell is marked. A typed page also gets a typewriter font with the step of the source, words are put together by that step («каб .» is «каб.»), and a word typed with blanks between its letters is one word with wide spacing. Joined cells were tried only on a page made in a unit test. When a part of a number stayed a picture, the rest of it is never written as a number: the line of that cell becomes one picture. A cell with a picture and no text has no paragraph to mark, so its neighbour in the row is marked.

After these, in this order: formulas (`formula.rs`), scenes as SVG (`svg.rs`), the page drawn in the window as a warning.

**H5 to H7 as built.** What differs from the plan above:

- A page goes this road when at least 20 letters are turned by more than 1.5 degrees and the regions hold at least 60 letters that the usual road would lose or tear. Scans never go it.
- Everything on such a page is anchored, ordinary text too, so the page cannot run over. The text is cut into pieces (`pieces.rs`) at gaps of 14 points and between texts that stand beside each other. A frame of text reaches to the bottom of the sheet: what does not fit is cut off without a sign, and this gives a longer translation room.
- The strokes and pictures of one region are joined into one picture, because Word and LibreOffice need long for many floating objects. A QR code or a barcode is one picture.
- A table turned by 90 or 270 degrees becomes an ordinary table with turned text in its cells: LibreOffice never finishes a table in a box with turned text.
- Text on a spiral is one ordinary paragraph inside a thin outline. No path of Word is a spiral, and in short pieces a name could be cut in two.
- A turned arrow drawn as a letter becomes a letter on hard pages. A picture never shows a letter that is also text; a test guards it.
- In a table, a drawing with words over it, and words beside a table in the same cell, stand over the table at their places. In the cell they would make its row higher. The same goes for a signature that reaches over its cell.
- A single large letter on a ground of its own (an initial) is its own box, so the word it begins is read without it.
- The colour of the paper is written first, then text and tables, then drawings: LibreOffice puts a later thing over an earlier one, tables included.
- A white figure between two parts of a drawing belongs to the drawing. As a picture of its own it hid what was drawn over it, and no count of letters notices that.
- Letters in boxes are one word, however wide the substitute font is. Letters that overlap, as handwriting does, are parted where the file has a space and there is more room than usual in that run. Without both a name could not be found.
- A crossword is a drawing with a caption for each square; the number of a square is a caption too.
- A page is checked after it was built (`check.rs`): every letter is there once, and nothing stands in the flow. If not, the usual road takes the page. It does not see a lost space or a lost stroke.

Limits: more than 40 boxes on a page remain where a drawing has more than 40 separate captions. Handwriting fonts are replaced by an ordinary one made narrower. Formulas stay as the usual road writes them.

**Order.** H0. Then H1, H2, H3, H4 and H10 at once: they share no file. Then H6, H7, H8 and H5. H9 joins them. `layout.rs` is changed only by H5; if H6 needs a function of it made visible, H5 does that in H0's commit or on request.

**Every task ends with** the thirteen documents of the corpus and the control set compared with the release before it. A changed document that was not meant to change is a failure, also if it looks better.

## Risks

- **Real Word.** Turned text boxes, paths with angles, and boxes with tables are valid but unseen. If Word shows one of them badly, only H2 changes.
- **The road of today must stay.** The danger is a false sign of trouble, not a wrong scene. This is why `plan` answers `None` by default.
- **Editing.** A page of boxes is awkward to edit. It is right for a chart and wrong for a contract, so flow wins wherever the letters are upright and in lines.
- **Longer translations.** A caption between two strokes has no room to grow. Shrinking helps to 70 %, then a person must look.
- **Names cut in two by a drawing**, half on each side of a stroke. The lines of a caption are joined first; what remains apart is not found, as today.

## Before the builders start

Ten files made by the experiments should be opened in Word once, by a person: is slanted text slanted, does the 180 degree table stand on its head, does the SVG show, does the text follow the circle, and are there nine pages? H2, H6 and H7 rest on these answers. H1, H3, H4, H5, H8 and H10 do not.

## Experiments of 30.12.2026

Made by a script outside the program, from the hard file. "Valid" means no remark from the Open XML validator for Office 2019 and Microsoft 365. Times were taken while other work ran and are rough.

| Question | Result |
|---|---|
| Picture of every page and a box per line, 2346 boxes | Valid. 9 pages. 51 s in LibreOffice. Places right; narrow boxes lost their last words |
| The same in one group per page | Valid. LibreOffice did not finish in 100 s |
| Slanted text box (`rot`) | Valid. LibreOffice turns the box but keeps the letters upright. The attribute `rot` of the text body did not help. With the WordArt path `textPlain` the text is slanted, but stretched to the box |
| Quarter turns (`vert`, `vert270`) | Valid and right |
| Text on `textArchUp`, `textArchDown`, `textCircle` | Valid and right in LibreOffice, one paragraph each |
| Eleven ways to slant a text of two lines: `rot`, `textNoShape`, groups, `upright`, VML | LibreOffice slants only `textPlain` outside a group, and the VML path, whose text is an attribute and not a paragraph. `textPlain` together with `vert` is a tangle there |
| SVG with a PNG beside it | Valid. LibreOffice shows the SVG, dashes and faint lines included. 1.0 MB of SVG against 4.8 MB of PNG at 200 dpi for the nine pages |
| EMF (made by Inkscape) | Valid. Dashes became solid and faint curves opaque; the scan grew from 3.0 to 6.4 MB. Rejected |
| Table with a table inside, in a box | Upright: valid and right. 180 degrees: valid, shown upright. `vert270`: LibreOffice hangs |
| Box with too much text | Cut off, no new page |
| Formula as OMML | Valid and right |
| Hiding in text boxes | Names on one line were replaced; the same surnames alone elsewhere were reported as leaks. A name spaced out letter by letter was neither, tested apart in small files |
| Drawing a page to compare with | 9 pages at 96 dpi: 0.5 s with MuPDF, 0.7 s with Poppler. PDFium not measured. MuPDF is only for experiments: its licence does not allow it in the program |

## What the program does now

- **Only in the full copy** (ADR-007, second form). The text form has no places, so `layout.rs` reads a hard page for it like any other page and makes no boxes. If a box should come there all the same, its paragraphs join the text (`plain.rs`).
- **Squares and codes in the text form** (`plain/squares.rs`). A row of ruled squares with one letter in each is one line with the words beside it: «Зав. № ШУ 3000 М2 БИС 0417». An empty square and the gap between two groups become a blank; no hyphen is added. A row like «1 2 3 4 5» or "X X X" stays a table, and so do wide cells. On hard pages the bars of a printed code, which look like short lines to write on, are dropped with the rows and columns that held nothing else.
- **Slanted text** is a box with the path `textPlain`, not in a group: the letters fill the box, so the box has the size of the ink. LibreOffice shows it slanted. Steeper than 45 degrees it shows a quarter turn, because the box there needs `vert` and a rest of rotation.
- **A block turned by 180 degrees** is one box with its table, code and signature inside. LibreOffice shows all of it upright; Word is expected to turn all of it, which nobody has seen yet.
- **Widths and sizes** (`measure.rs`): the letters of every look are measured against the font that Word will use. Handwriting becomes smaller down to 78 %, everything else narrower or wider.
- **Distance of lines** in a caption: a multiple of the font if all rows are equally high. Otherwise, and for the fonts of listings, the distance itself (`exact`), so that no row falls out of its box when another font stands in.
- **A listing** (`listing.rs`): numbers, code and remarks are three boxes with one paragraph for every line of the grid. This computer has no Lucida Console, so LibreOffice shows another font here.
- **Every text is seen.** Before the file is written, every placed box that is smaller than its text grows (`grown::hold`). **Measured** with the hard file in LibreOffice: every word of the upright and quarter-turned boxes is drawn inside its box; slanted and round ones were not measured.
- **Hiding, measured** with the hard file, the 4B model and all 25 questions answered "hide": 206 places hidden, no name left in the text, in stamps or in the names of objects, and every value restored. The untranslated file came back with all its parts identical.
- **A spiral** is an ordinary paragraph: no path of WordArt carries a text over several turns.

## Known faults

Seen in LibreOffice with the hard file. The causes come from reading the code and the numbers of the file, unless the table says otherwise; nothing here was tried out.

| Fault | Cause | Where to start |
|---|---|---|
| Page 5: a wire ends short of terminals 1, 5 and 9. Page 6: the connectors lose their first 3 points | A bent line is taken apart into straight pieces, and pieces of 4 points or less are dropped. The lost ones are exactly 4.0 and 3.0 points long | `pdf.rs`, `l.width() > 4.0` and `l.height() > 4.0`. The limit serves ordinary pages too: keep short pieces only if they touch a longer one of the same path |
| Page 6: the red dashed line of the calendar is solid | It stands on the border between two columns and becomes that border. `blocks::Edge` has no dashes | `Edge`, and the borders that `layout.rs` makes of `Pen` |
| Page 6: a gap in the connector from row 6 to row 7 | Probably the same: its level piece lies on the rule between two rows and is taken for it | As above. A line of another colour than the grid could stay a drawing |
| Page 6: labels of the outer ring stand upright near the top and the bottom | Not in the file, which has the exact angles. LibreOffice shows text steeper than 45 degrees only as a quarter turn | Nothing to do before the file was seen in Word |
| Page 5: the mark 8 under table 5.2 stands on the next letter | Not found | `layout.rs`, raised signs |
| Page 7: the end of the line under the map of cans lies over itself | Not in the file, where the line is one run. Not checked in Word | Nothing to do before the file was seen in Word |
| Page 9: the dot in the middle of the spiral lies behind the text | The spiral is an ordinary paragraph, and the dot is a drawing of its own | It can be deleted |
| A longer translation: the last words of three boxes are cut off in LibreOffice, two margin notes on page 2 and the second box of the chart on page 5. The user is told about page 2 but not about page 5 | On page 5 the box has a sign in Segoe UI Symbol, which this computer does not have, so the row may only be too long here. Not checked in Word | `grown.rs`: `hold` looks only at the file before hiding, `fit` trusts the widths of `fonts.rs` |
| A word cut over several lines of a caption stays cut, with ordinary hyphens | The search puts such a word together only when it goes on with a small letter (`detect.rs`, `loose_words`); a name in capitals on a stamp is not put together. One word with soft hyphens would be better for the translator and the search, but then Word must break it at the right places, which nobody has seen | `scene.rs`, `Caption::frame` |

## Every thing can be edited and deleted

A person may take anything out of the file before it is hidden. So text is text, a table is a table, and every stamp, signature, code and drawing is an object of its own (`blocks::Sort`), anchored to the sheet, without locks. Word lists them in its selection pane under invented names: `Stamp 2`, `Stamp 2 text`, `Signature 1`, `Barcode 1`, `Drawing 3`, `Text 12`. A name never has words of the document; hiding replaces the names anyway.

- The rings of a stamp are one picture; a signature that crosses them is another one, with its line apart from both.
- A stamp and its words are separate objects with the same number. In a group they would move together, but **measured:** LibreOffice does not slant the text of a group, whatever form it has.
- **Measured** with the hard file: 609 objects, deleted one by one. 605 go alone; two boxes and two tables take the pictures in their cells with them. For 39 of all kinds LibreOffice drew the pages again: nothing else had moved.
- One drawing is one picture: a single stroke of it cannot be deleted.

## A longer translation (`grown.rs`)

`restore` calls `grown::fit` once, just before the file is written.

- **Only our own boxes.** The writer marks every placed box (`wp:docPr`, `descr`) and every placed table (`w:tblDescription`) with `Placed text <page>`. Hiding removes the marks from the outgoing file, and restoring reads them from the original. A document without a mark is not changed at all. A box whose text is the text of the original is not changed either, except a title: titles of one font, weight and size get one size again.
- **One question.** Every page gets a map with squares of one point: lines of text, whole tables, and those places of the pictures where the colour changes. A setting is good when the new lines touch nothing that the old lines did not touch. An even ground is free. A pale pattern is free only for a text that stood on it already.
- **Order.** What stood on one line stays on one line if letters of 88 % or more are enough. Otherwise the box grows into free space; then letters down to 85 % of their width; then the size down to 80 %, never under 6 points; then the width down to 80 %. All paragraphs of a box or a table get the same step. Lines are measured with the widths of the font (`fonts::width`).
- **Tables.** A word that breaks inside a cell counts as a fault, and so does a table that leaves its place while a picture or a box stands on it.
- **Letters in squares** (handwriting with wide gaps) keep their width and size.
- **What has no room** gets the step with the fewest faults; smaller letters only when they are clearly better. The box becomes as large as its text, so that nothing is cut off, and the text is reported with its page (`Restored::tight`).
- **Measured** with the hard file and invented words, 1.2 times as long, in LibreOffice: no pair of words over each other, translated or not. On an earlier build it was 46 pairs without this step. 9 texts reported, on pages 1, 2, 7 and 9. 2.7 seconds and 140 MB for the whole restoring.
- **Not known:** real Word. Widths of letters outside Latin and Russian are taken from the letter they look like.
