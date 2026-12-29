# Requirements

## What we hide

| Type | Examples | Found by |
|---|---|---|
| Names of people | full, initials, in any grammatical case | model |
| Organisations | companies, banks, specific government bodies | model |
| Addresses, cities and other places | street, building, postal code | model + rules |
| Job titles | next to a person or in a signature | model |
| Other proper names | names of sites, trademarks | model |
| Dates | `03.07.1981`, `9 giugno 1974`, in words | rules + model |
| Amounts | in digits and in words | rules + model |
| Accounts, cards, bank codes | IBAN, BIC | rules with a checksum |
| Document numbers | passport, personal number, UNP, INN, RNOKPP, codice fiscale, P. IVA | rules |
| Phones, email, websites | | rules |
| All other digits | area, term | "any digit" rule |

**Exceptions for digits:** numbers of clauses, of articles of the document itself and of table columns. Without them the translation loses its meaning. They are visible during review and can be hidden manually.

**We do not hide laws** (owner's decision): the title, number, date and issuing body of a law, resolution, code or ministry order stay as they are. This is public data. The exception applies only to legislative and regulatory acts: the number and date of a contract, court decision, power of attorney or internal company order are hidden. If it is unclear what something is, we hide it and show it as a doubtful place.

**We do not hide currency names:** they are needed for a correct translation; only the amounts themselves are hidden.

## Features of version 1.0

- F1. Open DOCX, DOC and PDF by drag and drop or with a button. PDF with a text layer and scanned PDF.
- F2. Find data; show the document with highlighting, mark pages without findings.
- F3. Add or remove a finding in one action, across the whole document at once.
- F4. Save a DOCX with mocks and provide a ready-made request for the AI that can be copied.
- F5. Accept the translated DOCX, find the mocks, let the person check the spelling, restore the data.
- F6. Save a DOCX in the formatting of the original.
- F7. A list of recent cases; the program can be closed and the work continued tomorrow.
- F8. An "Update" button.
- F9. Installation from a single file together with the model, without the internet or administrator rights.

## Quality

- Q1. On the test set, numbers, accounts, email, phones: 100% recall. Names, addresses, organisations: at least 98% before human review, for each language.
- Q2. The saved file contains no confirmed original, including file properties, footnotes and hidden text.
- Q3. If the translation returned the mocks untouched or predictably changed, 100% are restored. The rest is shown as a list.
- Q4. A document of hundreds of pages is processed with visible progress, cancellation and resuming after a failure.
- Q5. Target machine: an ordinary laptop with Windows 11, 32 GB of memory and an integrated graphics card. The laptop stays usable for work during processing.

## Not in 1.0

Our own translation of the document, PDF output, cloud models, accounts, phone photos (see the [backlog](11-backlog.md)).
