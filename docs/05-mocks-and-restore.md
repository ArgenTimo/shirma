# Mocks and restoring data

The hardest part: the translator does not keep mocks literally. `Ковалёвой` becomes `Kovaleva`, `14 марта 2024 года` becomes `14 marzo 2024`, `1 280,00` becomes `1,280.00`.

## Properties of a mock

- The same type, language, gender and **grammatical case**: with correct endings around it, the translation comes out better.
- Does not match words of the original document or another mock.
- One original, one mock across the whole document.
- A mock is a natural word of the same kind, never a made-up mix of syllables. Surnames, first names, patronymics, towns and streets come from hand-made lists with ready case forms; an adjective stays an adjective (`Полесский` → `Боровский`), and a title of a firm becomes an ordinary short title (`«Медный фонарь»`). Only when a list runs out are two parts of real names joined.
- Generic words of an organisation are not replaced at all (see [Finding data](04-detection.md)), so its kind is translated naturally.
- Words of addresses are names too: the person "J. R. Lane", "12 Court Lane", «ул. Город», "Lane Logistics Ltd" get a stand-in for that word; the kind of the street and the legal form stay. "7 Lane" alone keeps the word: nothing tells whether it is a name. On the way back a word that has changed is a name, whatever the list says.
- Numbers keep their shape: digits and the letters of a series change, the country code of an IBAN stays. The mock is random: its checksum is not made wrong on purpose, and phones do not come from ranges reserved for examples.
- Email at `example.org`, links to `https://example.org/`, or another example domain when the document mentions this one.
- Dates of birth (and any other dates, if their switch is on) are shifted by a random number of days: the order of events is preserved and the year stays plausible. Dates separated by five years or more (a birth, an old passport) get different shifts, so a period that is easy to guess does not reveal them; time spans are exact only between close dates. The same date in digits and in words gets one mock.
- Amounts get a new value of the same shape. An amount in digits and the same amount in words get unrelated mocks, and totals do not add up; the request for the AI says not to correct them.
- Short numbers (`3`, `30`) get mocks that differ from each other and from the numbers left visible, growing by one digit when one-digit ones run out. In the translation such a number is replaced only if the paragraph has no more of them than there were mocks; otherwise the place is listed for the person.

A word in boxes or with blanks between its letters gets a mock with the same number of letters and the same blanks; each letter goes into its own box, so the formatting of the cells is not touched. On the way back the mock is searched for with and without the blanks. Real data with more letters than boxes puts the rest into the last box; with fewer, the last boxes stay empty.

Documents saved before version 0.4.1 are read without joining the boxes (`Case.combs`), because their marks count the paragraphs that way.

- A paper in two languages names the same people twice. A name met in the second language gets the same mock spelled in that language (`Семянюк` and `Семенюк`), and a long number written with another prefix keeps its invented digits and letters. The language is judged paragraph by paragraph, only by letters the other languages do not have.

Spellings of one number get mocks that are one number too (`hide/twins.rs`): both halves of a bilingual contract show the same invented contract number, tax number, passport, account, sum and postcode, each in its own alphabet and with its own separators. «+375 29…» and «8 029…» are one phone: the number after the code of the country is the same. A house has the same number beside the same street or town, and a town and a street are spelled in the language of their half (in a table each column is a half).

## The record

Every hidden place has a record: the original, the mock, the paragraph and the exact position in it. Before a file is saved the program checks that each place has a record and that the document holds exactly these mocks in these positions; otherwise no file is made. If no plausible mock can be made, a numbered key like `X0001` takes its place. Data whose mock is not found in the translation is listed for the person together with its place in the original.

The new file is then restored on the spot, untranslated, with the same search that later reads a translation, and every paragraph is compared with the original. If one differs, other mocks are tried twice; then each name of that paragraph becomes one numbered key, and only after that the numbers too, in all their spellings at once; if even that does not help, the place is shown to the person, who hides the whole line with one button, corrects it or saves the file as it is. An error in this check itself never stops the work: the file is made with a note.

A mock depends only on the secret seed of the case and on the hidden text, not on the other marks. When the marks change after a file was saved, the earlier list of mocks is kept in the case, and the translation is compared with every saved list.

## Request for the AI

Copied with a button: translate the attached Word document into the chosen language and return a finished `.docx`; do not create the document anew but replace the text paragraph by paragraph; keep all paragraphs and tables in the same order; add no headings, notes or explanations; carry names, numbers, dates and amounts over exactly, even if they look strange or a total does not add up; write names the same way throughout.

The translation is accepted as a Word file or as pasted text.

## Finding mocks in the translation

1. The program finds the document: the one whose mocks occur most in the translation. If fewer than about a third of them do, it says that the translation does not belong to any document.
2. Paragraphs of the original and the translation are matched by order, digits, mocks, length and place in a table; one paragraph may match up to six, and a whole cell written as one paragraph takes all paragraphs of that cell (`align.rs`). Nothing in this depends on the language. Paragraphs that moved, such as a header put into the text, are matched afterwards by what they share.
3. In a pair of paragraphs it searches by the kind of data: codes by letters and digits; dates by value; numbers by digits; organisations and job titles by their known translations; names by similar spelling in any alphabet and case. Between Cyrillic and Latin every letter has a list of its spellings (passports of Belarus, Russia and Ukraine, ISO 9, BGN, everyday habits), and first names and patronymics are known in all three languages (`sound.rs`); each part of a name is looked for by itself. A Latin stand-in in a Cyrillic translation is looked for by its sound (`foreign.rs`): every group of letters has the ways a translator may hear it, «Грысдэйл» for "Grisdale", «К. Г.» for "C. G.", with the endings of the cases, and the real name takes the same case. A visible name of the document that sounds as close is never taken. Exact kinds go first, names and short numbers last.
   A paragraph sent back unchanged is not searched at all: every mock stands where it was put, and the paragraph returns letter for letter, whatever the language of the rest.
4. What was not found in its own paragraph is searched for in the others, if the paragraphs do not match one to one; short numbers only nearby.
5. Real data that already stands in the translation is reported as such: the translation was probably made from the original.
6. The last resort, only if the paragraphs match one to one: when a paragraph has exactly as many unexplained numbers of the same look as hidden ones that were not found, the originals are put there in order and listed for checking.
7. The remainder is listed for the person. The model is not used in this search.

If a mock was not found, or a word of the finished text can be read as a mock in any of these spellings, the file is not saved yet: the person first sees the list of what stayed invented, then saves.

All the places found are replaced in one pass, so that an inserted original is not taken for another mock. Words that still resemble mocks are listed too.

A value comes back with all its parts or not at all. This includes the numbers inside a value of any kind: a model may take "Ms Helen Marsh Flat 7, 318 Station Road" for one person, and a real street next to an invented house is a wrong address that nobody notices. Invented numbers left beside words that were put back are listed.

A name comes back whole or not at all: when a part of it is not found, or two hidden parts of one name do not both come back, the whole name stays invented and is listed. A real surname next to an invented initial would look right and go unnoticed. A repeated mock is replaced everywhere, and anything that still looks like a mock is reported.

Text pasted from a chat loses its Markdown marks and the greeting line; bold and italic words are remembered. A Markdown table, or lines with tabs copied from the page of a chat, become a table again if the original has tables with as many columns.

## How to write real data in another language

The target language is judged from the text that came back, but without the mocks (in a Russian paper they may all be spelled in Belarusian) and without the paragraphs that nobody translated. A paragraph whose visible words are still those of the original keeps its names as they were; a line with fewer than four words is judged together with its neighbours. A line that holds nothing but mocks is judged in the same way, since «В. Д. Кравчук» is written alike in three languages; what the person has written in the table of spellings is always used in such a line. If too little is left to judge by, the language is that of the original.

Returning the source string is not enough: `Мельниковой О.П.` cannot be left in Cyrillic in an Italian text. The program suggests, the person checks everything in a table.

| Type | What we do |
|---|---|
| English and Italian names in Belarusian, Russian, Ukrainian | By the sound: "Crane" is «Крэйн», «Крейн». `foreign.txt` has names, towns, titles and words of addresses with a spelling of their own ("Mr" is «спадар»). The local model is asked for a second opinion for at most 20 seconds; it is shown only if it sounds like the name, and never replaces the rules |
| Postcodes, codes, user names | Never changed: "WR9 4ZZ", "KDM-418-2057" |
| Names | Nominative case and transliteration. The spelling in the passport may differ, so the field is always shown |
| Russian names in Belarusian | First names, patronymics and towns by tradition («Николай» → «Мікалай»), other words by the rules that need no stress («Притыцкого» → «Прытыцкага»). «о» and «е» that may be without stress stay as they are. The field is always marked for a look |
| A name in a Slavic translation | The form matching the mock's case in that place |
| Dates in digits | The real value in the format chosen by the translator; not in the table |
| Amounts and numbers in digits | The real value with the separators chosen by the translator; not in the table |
| Dates and numbers in words, job titles | The local model translates, the person confirms. If the model is not available, the original text is offered |
| Cities and addresses | Dictionary of known cities, otherwise transliteration |
| Organisations | The name is transliterated; quotation marks and legal form stay as in the translation |
| Document numbers, accounts, phones, email | Unchanged; not in the table. The letters of a series become Latin in an English or Italian text, but not in the half that stayed in Cyrillic |

The person sees all this as one table (`desk/returning.rs`): the original, the stand-in, the result, and every place in both texts. A row is "missing" when a value has no place in the translation, "check" when the program is not certain (the spelling comes from rules or the model, a word was found by a sound that is not the only one, a number was put by its place), and "ready" otherwise. The person changes a result, accepts a row, puts a value on a word or takes it away; each step is stored in the case at once and one step can be undone. A file is not saved while a value is missing or a word looks like a stand-in, unless the person says so; unchecked rows are mentioned once.

Confirmed spellings are stored only in the case. Shared memory between documents is in the backlog: it would be a separate store of personal data.

## Assembly

The finished document is the original with other text in it. Styles, tables, pictures, fields, sections and everything else that is not text never leave the original, so nothing the translator does to them matters.

- **A paragraph with a pair** gets the translated text (`fit.rs`).
- **Split paragraphs** are joined again. **Merged ones** are cut where the hidden data, the numbers and a mark or a title show the border; without a clear border the whole text goes to the first paragraph and the others are removed. Text of different cells is always cut.
- **The same text twice** (first-page and ordinary headers, the copy of a text box for old versions of Word) is translated from one of them.
- **Places of the page (`places.rs`):** in a document made from a PDF signatures and stamps stand at fixed places. When a translated paragraph takes fewer or more lines (estimated from the widths of the letters), the next wide gap of the page becomes wider or narrower by as much, so the text under it stays beside its signature. Documents made in Word are not touched.
- **Only in the translation:** a new paragraph next to its neighbour, in its style but without a number, and in the list `added`. A merged cell written out in every cell is not repeated.
- **Only in the original, or returned in the old language:** the original text stays and is in the list `untranslated`. Old and new language can be told apart only when their alphabets differ.
- **Too little in common** (half of the translation or four fifths of the original have no pair): the data is restored directly in the file received, with its own formatting, and the program says so. The grey dots in it become the original pictures again.

### Text boxes

Scripts of AIs do not see text boxes. In the file for the translator their paragraphs stand on the page, right after the paragraph that holds the box, in the order in which the program counts paragraphs, so every number stays (`sanitize::lift`). The empty shapes are left out; a picture grouped with a box stays, grey. The finished document has the boxes, because it is made from the original.

- **A mark for every paragraph:** a hidden bookmark `_Box12` with the number of the paragraph. `align.rs` uses it as a hint, so a caption that was moved finds its box. A number or a name in the text says more than the mark. A file made anew has no marks; then order, numbers, names and length decide, as everywhere. Two captions of plain words that changed places in such a file cannot be told apart.
- **Joined captions** are always cut, as the text of different cells is. The cut may be wrong when nothing shows the border.
- **A new caption** is put on the page beside the paragraph that holds the box, not into the box, where it would be cut off, and is in the list `added`.
- **A drawing written twice** (`mc:Fallback` for old versions of Word) is sent once; both copies get the translation. An empty line of the least height keeps the number of the copy.
- A box deleted with tracked changes, or one that cannot be taken out without changing the numbers of paragraphs, stays where it is. Its data is hidden all the same.

### Formatting inside a paragraph

Formatting follows the words, not their position. For every stretch between tabs, in this order:

1. The translator's own runs, if they still differ from each other. When all the runs are there, they match one to one; otherwise bold goes to the bold run of the original, even in another order: the text then gets a run of its own with the original's properties.
2. Hidden data and equal text (numbers, Latin words): their places are known on both sides.
3. Position, length, and the marks around: a label ends with its colon, a word in quotation marks stays in them.

The rest takes the ordinary formatting. All the text put into the first run, as scripts often do, therefore does not become bold as a whole. Without runs from the translator, step 3 is a guess: a bold word in the middle of a sentence may land on its neighbour.

Page numbers and other counted fields keep their own values. A link or a tracked insertion that the translator's script did not see keeps its original text and is reported.

Pages will not match one to one, because the translation has a different length. Fonts are never made smaller. A table row with an exact height becomes "at least" only if a longer text would be cut in it; this is an estimate by the number of letters.
