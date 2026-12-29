# Mocks and restoring data

The hardest part: the translator does not keep mocks literally. `Ковалёвой` becomes `Kovaleva`, `14 марта 2024 года` becomes `14 marzo 2024`, `1 280,00` becomes `1,280.00`.

## Properties of a mock

- The same type, language, gender, number and **grammatical case**: with correct endings around it, the translation comes out better.
- Unique within the document; does not match any word of the original or any other mock, including after transliteration.
- One original, one mock across the whole document.
- Names and cities come from a hand-made dictionary with ready case forms and expected spellings in other languages.
- Numbers keep their shape (letters, digits, spaces). The checksum is deliberately wrong so that the number does not turn out to be someone's.
- Email at `example.org`. Phones from ranges reserved for examples, where they exist.
- Dates are shifted by a random number of days: the order of events is preserved and the year stays plausible. Dates separated by five years or more (a birth, an old passport) get different shifts, so a period that is easy to guess does not reveal them; time spans are exact only between close dates.
- Amounts get a new value of the same length. The link between "in digits" and "in words" is preserved. Table totals do not add up after replacement; the request for the AI says so.
- Short numbers (`3`, `30`) are never unique, so their mocks differ from each other and from the numbers left visible, growing by one digit when one-digit ones run out. In the translation such a number is replaced only if the paragraph has no more of them than there were mocks; otherwise the place is listed for the person.

## The record

Every hidden place has a record: the original, the mock, the paragraph and the exact position in it. Before a file is saved the program checks that each place has a record and that the document holds exactly these mocks in these positions; otherwise no file is made. If no plausible mock can be made, a numbered key like `X0001` takes its place. Data whose mock is not found in the translation is listed for the person together with its place in the original.

## Request for the AI

Copied with a button: translate into the chosen language, return a Word file with the same order of paragraphs and tables, do not change names, numbers and amounts, do not correct totals, do not skip anything and do not add explanations.

## Finding mocks in the translation

1. We match paragraphs and cells of the original and the translation by order, structure and mocks found.
2. In a pair of paragraphs we search in turn: exact match → the same ignoring spaces and letter case → a known form or transliteration → parsing a date or number by value → similar spelling.
3. For what we did not find, we ask the local model, with the same quote check.
4. The remainder is shown to the person. Two candidates for one place are also decided by the person.

All the places found are replaced in one pass, so that an inserted original is not taken for another mock.

A name comes back whole or not at all: when a part of it is not found, or two hidden parts of one name do not both come back, the whole name stays invented and is listed. A real surname next to an invented initial would look right and go unnoticed. A repeated mock is replaced everywhere, and anything that still looks like a mock is reported.

Text pasted from a chat loses its Markdown marks and the greeting line; a Markdown table becomes cells again when that gives the structure of the original.

## How to write real data in another language

Returning the source string is not enough: `Мельниковой О.П.` cannot be left in Cyrillic in an Italian text.

| Type | What we do |
|---|---|
| Names | Transliteration by the chosen rules. The spelling in the passport may differ, so the field is always shown |
| A name in a Slavic translation | Nominative case, then the form matching the mock's case in that place |
| Dates, amounts | The real value in the format chosen by the translator |
| In words | Code turns the number into words, the person confirms |
| Cities | Dictionary of known names, otherwise transliteration |
| Organisations | Quotation marks and legal form from the translation, the name is transliterated |
| Job titles | The local model suggests, the person confirms |
| Numbers, accounts, email | Unchanged |

Confirmed spellings are stored only in the case. Shared memory between documents is in the backlog: it would be a separate store of personal data.

## Assembly

- **The structure matched:** we take the frame of the original and insert the translated text into its paragraphs. Formatting inside a paragraph (a bold word) is carried over by mocks and position; if that fails, the paragraph gets its main formatting.
- **The structure differs in places:** what was matched goes into the frame, disputed paragraphs are shown.
- **The structure is entirely different:** we warn the person and restore the data directly in the file we were given, with its own formatting.

Pages will not match one to one, because the translation has a different length. Order, styles, tables, margins and explicit breaks are preserved.
