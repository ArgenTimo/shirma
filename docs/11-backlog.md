# Backlog after 1.0

1. **Photos of documents.** Done in 0.4: the sheet is found, straightened, flattened and lit evenly. Left: HEIC, stitching several pictures together, strongly crumpled sheets (candidate: the UVDoc model).
2. **Handwriting recognition** (owner's request): forms filled in by hand, notes, signatures with the name written out. The same five languages. Start with a measurement: the model card of `PP-OCRv6_medium_rec_cyrillic` claims handwritten Cyrillic; for Latin script a model has to be found. Text recognised from handwriting is always treated as a doubtful place: we show it next to the scan fragment, the person confirms. Handwritten digits are verified by checksum where there is one.
3. Recognise and describe stamps, logos and pictures in words. The text form leaves stamps out and says «[логотип/картинка]» for every other picture. One day it could name the kind (seal, signature, coat of arms, code, chart) and give the words: a round stamp unrolled into a strip reads like an ordinary row. What is not surely read must be said to be unread, and the words of a stamp have to go through the search for confidential data.
4. Spelling memory: "this client is always written this way". Encrypted, optional.
5. Excel, PowerPoint, RTF, ODT.
6. Bilingual output: original and translation side by side.
7. Fine-tuning the small search model on synthetic data to replace the large one.
8. Interface in other languages.
9. Draft translation by a local model, without an external service.
10. macOS.
11. **Next version: marking what is wrong on a page** (owner's request). On the step "compare" the person draws a frame around a place that came out wrong and writes a comment in their own words; the local model then tries to repair exactly that place, and the page is shown again. Nothing leaves the computer.
12. Several documents in a queue, parallel loading. Postponed by the owner; an unfinished branch `queue` exists.
13. Processing modes a person understands at once: "faster" or "more exact, but longer" (more steps, more readers, a second look at doubtful places). Low priority. Separate from the speed modes, which are about heat.
14. Very hard layouts: certificates with borders and backgrounds, comb fields, tables with diagonal cells, stamps over text, text on its side. Step by step: every page is cut into regions, every region gets the tool that suits it.
15. Hiding and restoring, left after 0.4.1:
    - Names from Russian to Belarusian follow tradition (`belarus.txt`) or the rules that need no stress. An «о» or «е» that may be without stress stays as it is: «Рудаковай», where Belarusian may want «Рудакавай». A list of surnames would help; until then the person looks at the table. Russian to Ukrainian is still respelled letter by letter: «Николай» becomes «Ніколай», not «Микола», and the table could offer both.
    - A town whose own name ends in -ова (Орлова) loses its -а in the suggested spelling, because it looks like a genitive. A dictionary of towns, or the same town elsewhere in the document, should decide.
    - In a paper in two languages a word without telling letters is romanised by the rules of the whole document: «Гродно» in the Russian half of a Belarusian paper becomes "Hrodno", the series «ГР» becomes "HR". The language of the paragraph should be kept in the record.
    - An adjective of a region stands where the translator wrote a town: "Yasenevo Region" comes back as "Brestskaia Region", not "Brest Region".
    - Initials: when a stamp hides the first one, the original has only the second, so "M.A. Danilyuk" comes back as "S. Kovalchuk".
    - The same name in two languages is linked only by letters; names with different roots (Юрий, Георгий) are not linked. The list of first names has 43 rows.
    - The branch that shows lines which would not come back has a test for its command, but no document is known that leads there.
    - After the list of what stayed invented is read, the translation is assembled a second time. It could be kept.
    - A short address such as "7 Lane": only the number changes, the word stays.
    - An ordinary word used as a surname before a phone number inside a sentence is not asked about.
    - An address whose house number the translator put after the street is not found and has to be shown by hand.
    - Rare English names are spelled poorly in Belarusian («wh» at the beginning); such rows are always to be checked.
16. The text form of a PDF, left after 0.4.6 (the names are those of the papers in the test set):
    - Lost without a mark: a short «г.» after a year that a stamp touches (referral, photo); a comma at the end of a row, seen once in a photo of a certificate; a letter that the reader drops outside of any stamp ("UK GDPR" became "U GDPR", english, scan). A row that lies wholly inside a black rim and that the finder does not see is lost too.
    - The mark stands in the wrong place: a value of a table under a stamp leaves an empty cell and its mark is one row lower (supplement, «162/4,5», scan and photo).
    - The mark is of another kind: a signature that a stamp covers is «[рукописный текст]» or «[неразборчиво]» (contract and diploma, scan; contract, marks and medical, photo), and one in a digital paper (italian). In an English contract the signatures of both parties may stand behind the name of one.
    - The stamp of a doctor that is drawn, not typed, in a digital paper is «[логотип/картинка]» and is not counted (medical).
    - A mark where nothing is missing: behind an e-mail address that was read in two pieces (report, scan), and for letters of a rim (supplement, scan).
    - Captions «(подпись)» and «(инициалы, фамилия)» stay behind «М.П.» in a digital certificate; two words there lost the space between them.
    - The title of a diploma is not bold when the rows around it are capitals too; a paragraph ends after a name written by hand although the sentence goes on; «Страница 1 из 3» stays when it stands higher than the lowest tenth of the page.
    - Not measured: photos of handwriting, and a long hard PDF in the text form.
