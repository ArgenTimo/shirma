# Finding data

What is hidden and what stays readable is decided in the [requirements](01-requirements.md): the tables there are the policy, this page tells how it is carried out.

Every finding has a kind. `Kind::hidden_by_default()` is false for ordinary dates, plain numbers and posts: they are found, shown as open and can be switched on. `detect::chosen` picks the kinds that are on.

One place may be found as several kinds. After the merge a finding keeps the main kind and the others in `also`, and it opens only when all of them are switched off: a switch never shows what another switch hides. A unit number beside a company ("Suite 5, … Ltd") is an address of its own; the company stays a company. Make findings with `Finding::new`, change the kind with `becomes`.

Names that need no model: `rules::introduced` finds a name after a relative («со слов жены …»), after «зовут», in a greeting and after one initial; a well-known first name (`mock::known_name`) standing alone is hidden too. An ordinary word in such a place is a question (`detect/evidence.rs`, see below).

Three layers add up: rules, the model, and a search across the whole document. The model only suggests: code decides whether a word can point at somebody.

## Layer 1. Rules (`rules.rs`)

Everything with a shape or a label is found without the model, so it does not depend on its mood.

- Accounts: IBAN, BIC, cards, sort codes, numbers after `р/с`, "account". The date and the last digits of a card.
- Numbers of documents: known shapes (personal number, codice fiscale, passports, plates, HRB) and any code after `№`, `номер`, "ref", `УНП`, "VIN". A number after `школа №`, `таблица №`, `протокол №` is only counted and stays. A code without a label counts if it has seven digits or mixes capitals with digits. A series of up to four letters and five or more digits is taken after any word for a paper («свидетельство о регистрации MAA 716402»), without a `№`; names of standards are not a series.
- Phones, email, links, logins, passwords and door codes after their label or by their look. A town number of five to seven digits («218 74 36») is a phone after «Исп.», «Вык.», «Вик.» or right after a name with initials, on the same line, on the next one or in the cell beside; with nobody near, it is a question.
- Dates in digits and words. A date is one of **birth or death** if the words around say so (`родилась`, `г.р.`, "born on"), if the cell before is such a label, if it follows a name and is old enough, or if the same day is a birth date elsewhere in the document. The head of a column is a label too: under "Nato a / il" the dates are births, under «Дата основания» or "Nominato il" they are not.
- Sums: next to a currency, or with two decimals where the table speaks of money. After «Итого», "Total", "Totale" two decimals are enough.
- Addresses, postcodes, towns after `г.`, before a street, a postcode or a province in brackets.
- People: initials with a surname, a name with a patronymic, a name after a title ("Mr", "Sig.ra") or after a label (`ФИО:`, "Cognome" in the cell before).
- The words around are stronger than a list of words (`detect/evidence.rs`). «Липень», "Price", "Marzo" are ordinary words and surnames, so the lists alone must never keep one visible in silence. After the rules a second look goes over every place where somebody must be named and nothing is hidden. Hidden: the word after two initials (or before them, if nothing better stands after), after "Mr", "sig.", «господин», after a label of a surname («Фамилия: Май»), and the surname beside a first name with a patronymic. Asked about: the word after or before one initial, after «жена», "Dear", "Holder:", «Исп.», before a town phone on a line of its own («Липень 55 04 19»), beside a first name, letters that a scan spoiled, and the second word when both sides of the initials could be the name. Silent: actions («Согласовано»), labels of a person, countries, posts when the name is on the other side, letters of a list («А. … Б. … В. Приложения») and "U.S.", "P.O.".
- A surname that is an ordinary word is hidden in its other cases too («Липеня», «Липеню»). At the start of a sentence, in a line of capitals and beside another ordinary Latin word ("Purchase Price") it is a question. In small letters it stays, and so does a month in a date («5 Ліпеня 2026», "5 March").
- Organisations: a legal form with a name, a title in quotation marks after `предприятие`, an institution named after a place.

There is no net for "any word with a digit" any more: it hid marks, hours and tables. Checksums are not verified, so a typo in a number does not cancel a finding.

**References to laws** are recognised by the kind of act next to a number and a date. Names of people, phones and accounts are hidden even inside a reference.

### Words written letter by letter (`comb.rs`)

Forms have a box for every letter. A row of four or more cells with one letter or digit each is read as one word that stands in the paragraph of its first cell; the lists, the rules, the model, the window and the leak check see the word. Not words: the heads of columns (1 2 3 4, А Б В Г), equal letters, grids of marks.

Letters with blanks between them («К О В А Л Ь», also with tabs, no-break spaces or in separate runs) stay as they are in the paragraph, but every search also looks at the text with the blanks taken out.

A word written like this that no rule and no list explains is a question for the person, unless all of it is ordinary words («Д О Г О В О Р»).

### The name inside an organisation

Only identifying words are hidden (`judge::identifying`):

| Text | Hidden |
|---|---|
| `Полесский государственный аграрный колледж` | `Полесский` |
| `Советским РОВД г. Гомеля` | `Советским`, `Гомеля` |
| `ОАО «Сож-Банк»` | `«Сож-Банк»` |
| "Northmere Savings Bank plc" | "Northmere" |
| "Tribunale di Rovigo" | "Rovigo" |
| `Министерство финансов`, "Bank of Italy", `кафедра хирургии` | nothing |

## Layer 2. Model (`detect/ask.rs`)

The model is small, slow and heats the laptop, so it gets only what it is needed for: sentences with a capitalised word that is not in the lists of ordinary words, not found by the rules and not known from earlier pages. Lines that differ only in digits are sent once. A page of a transcript or a table of sums is often not sent at all.

It returns four short lists: addresses, organisations, people, places. We look for each quote in the text; the kind of spaces, quotation marks and dashes does not matter. If it is not there, we look for it broken over two lines, then for its words with a capital letter, then for similar words: these become doubts. If nothing fits, the page is marked as unchecked.

**Every answer is checked in code** (`detect/judge.rs`). Dropped without a question: words in small letters, words from the lists `common.txt` and `generic.txt` (institutions, professions, subjects, headings) in any grammatical case, words with endings of notions (`-ение`, `-логия`, "-tion"), words that the document also writes in small letters, rubbish of a bad scan (capitals inside a word, two alphabets in one word, no vowels).

The document text is passed as data. Instructions inside it have no force: the model has no tools, and the answer is constrained by a schema.

## Layer 3. Consolidation across the document

- What the rules or the model found on one page is searched for on all the others, including other grammatical cases, the other alphabet, initials and logins: `Мельникова Ольга Павловна`, `Мельниковой О.П.`, "melnikova85".
- Heads of columns, labels and courses are in `heads.txt` and compared letter by letter (by the base "Marco" would be the "marca" of a stamp); abbreviations of numbers and registers (`ЄКТС`, "CCIAA") are in `codes.txt` and count in capitals only: "Rea" is a surname.
- `nouns.txt` (Italian, 97 000 forms, 1.1 MB, from the lexemes of Wikidata, CC0, made by `tests/tools/nouns.py`) has no word that Wikidata knows as a surname, a first name or a settlement. If the model gives a name of such words alone, without quotation marks, a legal form, initials, a first name or a number, a person is asked: neither hidden nor passed over in silence. For Ukrainian and Belarusian there is no such free list (Wikidata has 390 and 49 nouns), so only `heads.txt` helps.
- An ordinary word that is also a surname (`Мороз`) is hidden only next to the rest of the name or where it is a name for sure.

Numbers are compared in three ways: by their letters and digits without separators, by letters that look the same, and by letters that sound the same («ТУ 5130-417-ШУ» is "TU 5130-417-SHU"). A four-digit part of a hidden number is hidden behind a `№` or «номер» and asked about elsewhere; years and round numbers are not. Where one sum of a column is hidden, all sums of the column are.

## Doubts and unchecked pages

A doubt is a word the person must decide about. It is asked only if a name is likely: a capitalised word that is not an ordinary one and has the form of a surname or a first name, or stands next to another such word, after a label or inside a sentence. Also words from distorted answers of the model, and a lonely number of five or six digits in a sentence.

A page is unchecked if the model gave no usable answer, or if a scan was read with a confidence below 0.9; on a better scan only the paragraphs with shaky letters are ([06-documents.md](06-documents.md)). The person reads it and confirms.

An empty or very poor answer on a page with visible names is not trusted: the page is asked again, framed as data. If three or more name-like words are still unnamed, the person has to read the page; one or two are shown as doubts.

Before saving there is one more search: hidden words and numbers that are still visible elsewhere stop the saving and are shown as exact words, see [Interface](02-ux.md). An ordinary word of a hidden title (`Северный` of `«Северный причал»`) does not count.

A word in capitals right after the role of a person («СУДДЗЯ РЭУТ», «ДИРЕКТОР ПОЛОЗ», "JUDGE MARLOCK") is a surname and is hidden, whatever the model calls it (`after_role` in `detect/evidence.rs`). It must stand in the first case, so «ДИРЕКТОР ШКОЛЫ» and «НОТАРИУС ГОРОДСКОГО ОКРУГА» stay, and it may not be an ordinary word of our lists, a role, a place of work, or an abbreviation («ДИРЕКТОР ТЭЦ»). Not certain are surnames that end like the second case («ГАЛУШКА», «ТОЛСТОЙ»), are ordinary words ("PRICE") or have three letters («КИМ»). After a role such a word is a question if a list of surnames has it, in capitals and with one capital letter («Адвоката Полоза», `surnames_after_role`). The lists are `surnames.txt` and `surnames_east.txt`: 15 000 family names in Cyrillic, 0.3 MB, from Wikidata (CC0), made by `tests/tools/surnames.py`, with four added by hand. After a role in the first case only the first case counts, so «НАЧАЛЬНИК ЦЕХА» is no question although somebody is called Цех.

**An ordinary word after a role is a question** (`detect/role.rs`). «Судья Липень», «ДИРЕКТОР МАЙ», "Judge Butterfly": our lists call the word an ordinary one, so the model was never asked about the line and nobody was told. Now a word with a capital letter in the first case right after a role is at least a question, whatever the lists and the model say. It works in five languages and also:

- over the department: «Начальник отдела кадров Липень», «Директор школы № 5 Май», "Manager of the finance department Price";
- over the place of a signature: «Директор ______ /Липень/», «Директор (подпись) Май»;
- in the next cell or line: «Директор | Липень», «Липень | директор».

Not asked: another case («Директор Школы»), a place of work or another role («Директор Клуб», «Секретарь Судья»), an abbreviation («ДИРЕКТОР ТЭЦ»), the rest of a title ("Director General", «Врач Лечащий»), a date ("Director July 2024"), a verb ("ATTORNEY MAY SELL"). In Latin letters there are no cases: there a word is left out if a dictionary has it as nobody's surname (`english.txt`, `nouns.txt`). In capitals «-А» may be the first case or the second («ФЛЕЙТА», «ЗАВОДА»): places of work are left out, the rest is asked about.

A role is a post, a profession, a party of a contract or of a trial, a student or a patient.

Measured without the model on 899 ordinary words that are surnames or could be («Липень», «Дуб», "Butterfly", "Lupo"; from Wikidata, the US Census of 2010 and dictionaries) after ten roles, in capitals and with one capital letter: of 17 980 places 5391 were silent before, 426 are now. What is left are mostly words that are no nouns, and «Бик», «Доктор», which are other words of papers. On our 17 sets of papers with the model nothing hidden was lost and there were three new questions; in the 39 files 44 questions instead of 43.

Still silent, because no role stands there: an ordinary word that opens a sentence («Липень подписал договор»), stands after a verb («Договор подписал Липень»), in a list of people, before the role («Липень, директор школы»), or after a role in another case («приказ директора Липеня»).

A single word that only the model calls a firm, in a line of capitals («ДЛЯ ГВИНТІВ» on a stamp), is a question. A legal form, quotation marks or a known name still hides it. The price: a real firm of one word on such a line is asked about too. Wherever the word stands in another form («ГВИНТ» and «ГВИНТІВ», small letters, the other alphabet), that place is a question as well: what the check before saving would find is what is asked.

A place in capitals alone in a cell of a table («БРАНДИЦЦО», with its postcode beside it) is a question. The heads of tables are not, nor is a word that stands in three cells or more. In an English document the head of the column or an address in the row must speak for it, since there is no dictionary of English nouns.

Labels of forms and heads of tables in five languages are listed in `detect/labels.rs` («УЛИЦА», "POSTCODE", «ЦЕХ», «ДОЛЖНОСТЬ»). A label is never a question, whatever its letters look like. It also tells what stands beside or under it:

- a town, a street and a postcode are hidden, whatever their words mean;
- a house number alone in its cell is hidden when a street stands in the same record; «ДОМ | 37» without a street stays, and so do numbers under «Кол-во» or «ДНЕЙ»;
- a trade, a mark or a level in capitals («ШВЕЙНЫЙ ЦЕХ», «ОПЛАЧЕН») is not asked about if a list knows every word of it as an ordinary one; any other word may be a name, and the usual rules decide;
- free words (a reason, a note, a title) are treated as before: they may name anybody.

A label answers the first filled cell after it and no other; only «УЛИЦА, ДОМ | ЛЕСНАЯ | 37» says itself that it has two answers. In a head row an unknown cell is a head only if all its words are ordinary or words of labels: somebody's name may stand there.

A Latin word alone in a cell, or alone in the line after a label ("ROSSETTI", "Clara"), is a question unless a list knows it as an ordinary word: the form of a Latin word does not tell a surname. The words of English and Italian forms are in `answers.txt`. Words that are surnames or first names too ("Baker", "Bianca") are left out of it on purpose, so they are asked about; the few that stay in it ("Parent", "Total", "Street") are usual words of forms.

`english.txt` (56 000 words, 0.5 MB) is a dictionary for the rest of English, made by `tests/tools/english.py` from SCOWL. It has no word that SCOWL knows as a name and none that 100 people or more had as a surname in the US Census of 2010 (www.census.gov, "Frequently Occurring Surnames", a work of the US government). It is the weakest list: it silences a word only where nothing speaks for a person. Beside a title ("Dr") or a found name its words are questions. Beside or under a label that asks for a name ("Surname", "Holder", "Signature", "Cognome") every word is a question, whatever the lists say. `surnames.txt` has the ordinary words that 1000 people or more bear ("Price", "Powers"): they are questions though the other lists know them.

Measured on words nobody of us chose, each alone in a neutral cell. Cost: of 1094 different words with a capital from blank US tax forms, 169 are questions (15 %). These are tax forms only; other English forms and Italian ones are not measured this way. Safety: of the 1000 commonest US surnames that are also English words, 24 stay silent, all of them usual words of forms in `answers.txt` ("Street", "Driver", "Parent").

SCOWL is Copyright 2000-2011 by Kevin Atkinson: "Permission to use, copy, modify, distribute and sell these word lists, the associated scripts, the output created from the scripts, and its documentation for any purpose is hereby granted without fee, provided that the above copyright notice appears in all copies and that both that copyright notice and this permission notice appear in supporting documentation. Kevin Atkinson makes no representations about the suitability of this array for any purpose. It is provided "as is" without express or implied warranty." The whole notice with its sources is in `packaging/licenses/SCOWL.txt`; the installer and `packaging/build-linux-app.sh` put it into the folder `licenses` of the program.

## Measuring

`shirma bench <file.json>` compares findings with documents marked up as `[[KIND|text]]`: recall and precision by kind, words hidden by mistake, doubts and repeats per page of 1800 characters. `SHIRMA_SERVER=none` measures the rules alone; `BENCH_CACHE=<folder>` keeps the answers of the model between runs. The invented documents are in `tests/fixtures/synthetic`.

## Where else we look in DOCX

As text: headers and footers, footnotes, endnotes, comments, text boxes, tracked changes (deleted text too), hidden text, charts and diagrams.

Erased or neutralised without searching: file properties, author names and dates of changes, link addresses, field codes, picture descriptions, embedded files (Excel too), macros, form data, bookmark names, and every part of the file that the program does not know.

Each picture is replaced with a grey placeholder of the same size, because it can hold signatures, stamps and scans. The finished translation is built on the original, so its pictures are there again. If the structure did not match and the received file is used, the placeholders stay.
