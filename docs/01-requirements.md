# Requirements

## What we hide

**The threat.** A stranger reads the masked file: at the translation service, in a leaked chat history, on a shared screen. They must not learn **who** the document is about and must not get anything they could **use**: a number of a document, an account, a contact. Everything else stays readable, because a text full of replaced words is translated badly and is hard to check.

| Hidden | Examples | After hiding | Found by |
|---|---|---|---|
| People | full names, initials, one surname, any grammatical case and alphabet, logins | `Мельниковой О.П.` → `Титовой С.А.` | rules + model |
| Private organisations and concrete institutions: only the part that is a name | `ООО «Ромашка»`, `Полесский государственный аграрный колледж` | `ООО «Медный фонарь»`, `Боровский государственный аграрный колледж` | rules + model |
| Addresses; towns and districts | street, house, flat, postcode, `г. Лида`, `Советский район` | another street and town in the same form | rules + model |
| Dates of birth and death | `03.07.1981 г.р.`, `nata il 9 giugno 1974` | a near date | rules |
| Numbers of documents and people | passport, personal and tax number, diploma, contract, case, invoice, policy, licence, cadastral number, VIN, number plate, `№ 05-11/2816` | the same shape with other characters | rules |
| Accounts, cards, bank codes | IBAN, BIC, card number and its date, sort code | the same shape | rules |
| Contacts and links | phone, extension, email, personal page, links | invented ones | rules |
| Passwords and door codes | `пароль: …`, "gate code 4471#" | other characters | rules |
| Sums of money (a separate switch) | `187 500 рублей`, in words too | another sum | rules |

| Not hidden | Examples |
|---|---|
| Ordinary dates | `Договор от 12.03.2024`, `1 сентября 2018 г.` |
| Laws and references to them | `статья 98 Кодекса`, `Закон … № 123-З`, "Companies Act 2006" |
| Generic words, also with a capital letter | `Университет`, `лаборатория бетона`, "Department of Cardiology", `ДОГОВОР` |
| State bodies of a whole country, countries, nationalities | `Министерство здравоохранения Республики Беларусь` |
| Posts, professions, specialities, school subjects, diagnoses, medicines | `Ректор`, `Столярное дело`, `Чтение чертежей` |
| Roles in a contract | `Продавец`, "Tenant" |
| Quantities, hours, marks, percentages, area, terms | `412/11`, `8 (восемь)`, `64,5 кв. м` |
| Numbers of clauses, pages, tables, wards, meetings | `п. 4.2`, `Таблица 3`, `протокол № 19` |
| Brands of common things, languages, months, currencies, zeros (`0,00`) | "Bluetooth", `английский язык` |

Dates, plain numbers and posts are still found. They are shown as open and can be hidden with a switch or by hand.

**A word in small letters is not hidden and not asked about.** The exceptions are a sum in words, a street with a house number (`ул. победная, 15`), a login, another form of a name already found (`мельникова`) and a name after a legal form (`ООО ромашка`).

**We do not hide laws** (owner's decision): the title, number, date and issuing body of a law, resolution, code or ministry order. The exception applies only to legislative and regulatory acts: the number of a contract, court decision, power of attorney or internal order is hidden.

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

- Q1. On the test set, numbers of documents, accounts, email, phones: 100% recall. Names, addresses, organisations: at least 98% before human review, for each language.
- Q2. The saved file contains no confirmed original, including file properties, footnotes and hidden text.
- Q3. If the translation returned the mocks untouched or predictably changed, 100% are restored. The rest is shown as a list.
- Q4. A document of hundreds of pages is processed with visible progress, cancellation and resuming after a failure. *In 0.2.0: progress and cancellation; no resuming.*
- Q5. Target machine: an ordinary laptop with Windows 11, 32 GB of memory and an integrated graphics card. The laptop stays usable for work during processing. *Not measured yet.*

## Not in 1.0

Our own translation of the document, PDF output, cloud models, accounts, phone photos (see the [backlog](11-backlog.md)).
