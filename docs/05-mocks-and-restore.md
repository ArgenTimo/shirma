# Mocks and restoring data

The hardest part: the translator does not keep mocks literally. `Ковалёвой` becomes `Kovaleva`, `14 марта 2024 года` becomes `14 marzo 2024`, `1 280,00` becomes `1,280.00`.

## Properties of a mock

- The same type, language, gender and **grammatical case**: with correct endings around it, the translation comes out better.
- Does not match words of the original document or another mock.
- One original, one mock across the whole document.
- Names and cities come from a hand-made dictionary with ready case forms. Organisations and job titles in it also have expected spellings in the other languages.
- Numbers keep their shape: digits change, Latin capital letters change, the country code of an IBAN and Cyrillic letters of a passport series stay. The mock is random: its checksum is not made wrong on purpose, and phones do not come from ranges reserved for examples.
- Email at `example.org`, links to `https://example.org/`.
- Dates are shifted by one random number of days for the whole document: the order of events and the time spans are preserved. A date in words becomes an ordinary date. A separate shift for dates far from the others is [decided](07-security.md), not in 0.2.0.
- Amounts get a new value of the same shape. An amount in digits and the same amount in words get unrelated mocks, and totals do not add up; the request for the AI says not to correct them.
- Short numbers (`3`, `30`) are not unique, so they are searched for only near their place.

## The record

Every hidden place has a record: the original, the mock, the paragraph and the exact position in it. Before a file is saved the program checks that each place has a record and that the document holds exactly these mocks in these positions; otherwise no file is made. If no plausible mock can be made, a numbered key like `X0001` takes its place. Data whose mock is not found in the translation is listed for the person together with its place in the original.

## Request for the AI

Copied with a button: translate the attached Word document into the chosen language and return a finished `.docx`; do not create the document anew but replace the text paragraph by paragraph; keep all paragraphs and tables in the same order; add no headings, notes or explanations; carry names, numbers, dates and amounts over exactly, even if they look strange or a total does not add up; write names the same way throughout.

The translation is accepted as a Word file or as pasted text.

## Finding mocks in the translation

1. The program finds the document: the one whose mocks occur most in the translation. If fewer than about a third of them do, it says that the translation does not belong to any document.
2. Paragraphs of the original and the translation are matched by order, digits, mocks and length.
3. In a pair of paragraphs it searches by the kind of data: codes by letters and digits; dates by value; numbers by digits; organisations and job titles by their known translations; names by similar spelling in any alphabet and case. Exact kinds go first, names and short numbers last.
4. What was not found in its own paragraph is searched for in the others, if the paragraphs do not match one to one; short numbers only nearby.
5. The remainder is listed for the person. The model is not used in this search.

All the places found are replaced in one pass, so that an inserted original is not taken for another mock. Words that still resemble mocks are listed too.

## How to write real data in another language

Returning the source string is not enough: `Мельниковой О.П.` cannot be left in Cyrillic in an Italian text. The program suggests, the person checks everything in a table.

| Type | What we do |
|---|---|
| Names | Nominative case and transliteration. The spelling in the passport may differ, so the field is always shown |
| A name in a Slavic translation | The form matching the mock's case in that place |
| Dates in digits | The real value in the format chosen by the translator; not in the table |
| Amounts and numbers in digits | The real value with the separators chosen by the translator; not in the table |
| Dates and numbers in words, job titles | The local model translates, the person confirms. If the model is not available, the original text is offered |
| Cities and addresses | Dictionary of known cities, otherwise transliteration |
| Organisations | The name is transliterated; quotation marks and legal form stay as in the translation |
| Document numbers, accounts, phones, email | Unchanged; not in the table |

Confirmed spellings are stored only in the case. Shared memory between documents is in the backlog: it would be a separate store of personal data.

## Assembly

- **Every paragraph has its pair:** we take the original and insert the translated text into its paragraphs. Formatting inside a paragraph (a bold word) is carried over by position. Words of automatic numbering are translated.
- **Otherwise:** the data is restored directly in the file received, with its own formatting, and the program says so.

Pages will not match one to one, because the translation has a different length.
