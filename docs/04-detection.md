# Finding data

Three layers add up. When in doubt, a place is hidden or shown to the person.

## Layer 1. Rules

- IBAN, BIC, Belarusian personal number, codice fiscale, passports of two letters or ten digits.
- Phones, email, websites.
- Dates in digits and words in five languages; amounts; numerals in words.
- Streets with house numbers; organisations with a legal form or in quotation marks; police and registry offices.
- **Safety net:** any word containing a digit is hidden, even if its type is not determined: UNP, INN, RNOKPP, P. IVA and card numbers without a rule of their own are caught here. The exceptions are listed in the [requirements](01-requirements.md).

Checksums are not verified, so a typo in a number does not cancel a finding. (Recognition of scans does use the IBAN checksum, see [Document formats](06-documents.md).)

**What the rules leave visible:**
- References to laws, recognised by the kind of act next to a number and date (`Закон`, `Постановление Министерства…`, `legge`, `D.Lgs.`, `Act`). Only inside the reference itself: the same date or number elsewhere is hidden. Phones, accounts and names of people are hidden even inside a reference. A name inside `… Act 1971` is shown as a doubt.
- Countries and ministries. If they are part of another name (`Bank of Italy`), the whole name is hidden.
- Roles and service words from a list (`Продавец`, `Tenant`, `ИНН`).

## Layer 2. Model

It receives the text of one page without repeated lines and lines without letters. It returns a type and an exact quote. We look for the quote in the text; the kind of spaces, quotation marks and dashes does not matter. If it is not there, we look for it broken over two lines, then for its words with a capital letter, then for similar words: these become doubts. If nothing fits, the page is marked as unchecked.

The document text is passed as data. Instructions inside it have no force: the model has no tools, and the answer is constrained by a schema.

## Layer 3. Consolidation across the document

- What is found on one page is searched for on all the others, including other grammatical cases and initials: `Мельникова Ольга Павловна`, `Мельниковой О.П.`
- A capitalised word that is not at the start of a sentence, that nobody marked, that is not a known role and that never occurs in lower case becomes a doubtful place.

## Doubts and unchecked pages

A doubt is a word the person must decide about: hide or leave. Doubts are unmarked capitalised words, words from distorted model answers, common phrases the model took for names, names inside acts, and, after something is hidden by hand, the same words in other grammatical cases.

A page is unchecked if the model gave no usable answer or an answer that does not match the text, or if a scan was read with a confidence below 0.9. The person reads it and confirms.

Before saving there is one more search: hidden words and numbers that are still visible elsewhere stop the saving and are shown as exact words, see [Interface](02-ux.md).

An empty or very poor answer on a page with visible names is not trusted: the page is asked again, framed as data. If three or more name-like words are still unnamed, the person has to read the page; one or two are shown as doubts.

## Where else we look in DOCX

As text: headers and footers, footnotes, endnotes, comments, text boxes, tracked changes (deleted text too), hidden text, charts and diagrams.

Erased or neutralised without searching: file properties, author names and dates of changes, link addresses, field codes, picture descriptions, embedded files (Excel too), macros, form data, bookmark names, and every part of the file that the program does not know.

Each picture is replaced with a grey placeholder of the same size, because it can hold signatures, stamps and scans. The finished translation is built on the original, so its pictures are there again. If the structure did not match and the received file is used, the placeholders stay.
