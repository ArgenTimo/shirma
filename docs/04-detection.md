# Finding data

Three layers add up. Any layer can add a finding but cannot cancel another layer's. One exception: references to laws, see below.

## Layer 1. Rules

- IBAN (mod 97), cards (Luhn), BIC, BIK, UNP, INN, RNOKPP, Belarusian personal number, codice fiscale, P. IVA, passports of five countries.
- Phones, email, websites.
- Dates in digits and words in five languages; numerals in words.
- **Safety net:** any word containing a digit is hidden, even if its type is not determined. The exceptions are listed in the [requirements](01-requirements.md).

A wrong checksum does not cancel a finding but lowers the confidence: documents contain typos.

- **References to laws** are recognised by the kind of act next to a number and date (`Закон`, `Постановление Министерства…`, `legge`, `D.Lgs.`, `Act`). This is the only rule that removes a finding, and only inside the reference itself. The same date or number elsewhere in the document is hidden.

## Layer 2. Model

It receives one page and the list of what has already been found. It returns a type and an exact quote. We find the quote in the text; if it is not there, we search again ignoring spaces and quotation mark style, then discard it and mark the page "check carefully".

The document text is passed as data. Instructions inside it have no force: the model has no tools, and the answer is constrained by a schema.

## Layer 3. Consolidation across the document

- What is found on one page is searched for on all the others, including other grammatical cases and initials: `Мельникова Ольга Павловна`, `Мельниковой О.П.`
- Forms of one person are merged into a record so that the mock is always the same.
- A capitalised word that is not at the start of a sentence, that nobody marked and that is not in the list of common legal words becomes a doubtful place.

## Where else we look in DOCX

Headers and footers, footnotes, comments, text boxes, tracked changes (deleted text too), hidden text, fields, link addresses, picture captions, embedded Excel tables, file properties, the file name.

Pictures can contain signatures, stamps and scans. By default each one is replaced with a grey placeholder of the same size and put back during assembly.

## Doubtful places

The top of the review screen shows: items found only by the model with an unclear type, unmarked capitalised words, pages with discarded answers, OCR with low confidence.
