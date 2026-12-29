# Requirements

## What we hide

| Type | Examples | Found by |
|---|---|---|
| Names of people | full, initials, in any grammatical case | model |
| Organisations | companies, banks, specific government bodies | model + rules |
| Addresses, cities and other places | street, building, postal code | model + rules |
| Job titles | next to a person or in a signature | model |
| Other proper names | names of sites, trademarks | model |
| Dates | `03.07.1981`, `9 giugno 1974`, in words | rules |
| Amounts | in digits and in words | rules |
| Accounts, cards, bank codes | IBAN, BIC | rules |
| Document numbers | passport, personal number, UNP, INN, RNOKPP, codice fiscale, P. IVA | rules |
| Phones, email, websites | | rules |
| All other digits | area, term | "any digit" rule |

**Exceptions for digits:** numbers of clauses, references to articles and clauses, a row of column numbers in a table, and values of zeros only (`0,00`). Without them the translation loses its meaning. They are visible during review and can be hidden manually.

**We do not hide laws** (owner's decision): the title, number, date and issuing body of a law, resolution, code or ministry order stay as they are. This is public data. The exception applies only to legislative and regulatory acts: the number and date of a contract, court decision, power of attorney or internal company order are hidden. If it is unclear what something is, we hide it or show it as a doubtful place.

**We do not hide** names of countries and ministries, roles (`Продавец`, `Tenant`) or currency names: they are needed for a correct translation.

## Features of version 1.0

| | Feature | In 0.2.0 |
|---|---|---|
| F1 | Open DOCX, DOC and PDF by drag and drop or with a button; PDF with a text layer and scanned PDF | yes, except DOC: the program asks to save it as `.docx` |
| F2 | Find data; show the document with highlighting, mark pages without findings | yes, except the marks on pages |
| F3 | Add or remove a finding in one action, across the whole document at once | yes |
| F4 | Save a DOCX with mocks and provide a ready-made request for the AI that can be copied | yes |
| F5 | Accept the translation, find the mocks, let the person check the spelling, restore the data | yes, as a DOCX or as pasted text |
| F6 | Save a DOCX in the formatting of the original | yes, if the paragraphs match |
| F7 | A list of recent cases; the program can be closed and the work continued tomorrow | yes, once the document has been read |
| F8 | An "Update" button | yes, on Windows |
| F9 | Installation from a single file together with the model, without the internet or administrator rights | yes; checked parts are listed in the [roadmap](10-roadmap.md) |

## Quality

These are targets. What has been measured is in [Models](12-models.md) and the [roadmap](10-roadmap.md).

- Q1. On the test set, numbers, accounts, email, phones: 100% recall. Names, addresses, organisations: at least 98% before human review, for each language.
- Q2. The saved file contains no confirmed original, including file properties, footnotes and hidden text.
- Q3. If the translation returned the mocks untouched or predictably changed, 100% are restored. The rest is shown as a list.
- Q4. A document of hundreds of pages is processed with visible progress, cancellation and resuming after a failure. *In 0.2.0: progress and cancellation; no resuming.*
- Q5. Target machine: an ordinary laptop with Windows 11, 32 GB of memory and an integrated graphics card. The laptop stays usable for work during processing. *Not measured yet.*

## Not in 1.0

Our own translation of the document, PDF output, cloud models, accounts, phone photos (see the [backlog](11-backlog.md)).
