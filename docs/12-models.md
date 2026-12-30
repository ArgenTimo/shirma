# Models

Versions, sources, licences and checksums are in [`models.lock.json`](../models.lock.json).

| Model | Role | In 0.2.0 |
|---|---|---|
| Qwen3.5-4B Q4_K_M | finding data; translating job titles and words for numbers | yes |
| PP-OCRv6_small_det | finding lines on a scan | yes |
| cyrillic_PP-OCRv5_mobile_rec | reading lines: Cyrillic and basic Latin | yes |
| latin_PP-OCRv5_mobile_rec | reading lines in Latin script and long numbers | yes |
| PP-DocLayoutV4, PP-OCRv6 Cyrillic small and medium, UVDoc | scans, planned for 0.4.0, see below | no |
| GLiNER2 PII multi | fast search, [ADR-003](adr/README.md) | no, only measured |

## Finding data, measured on 29.12.2026

Two sets of made-up documents, one per language: `corpus.json` (the rules were tuned on it) and `control.json` (written before the first run; the rules were not fitted to it, except for one fix below). A finding counts if all its letters and digits are hidden. The first column was measured with the detection code of 0.3.0; the times are from 0.2.0.

| | Qwen3.5-4B Q4_K_M + rules | GLiNER2 PII multi + "any digit" |
|---|---|---|
| Control set | **54 of 54** | 48 of 54 |
| of which Belarusian | 11 of 11 | 10 of 11 |
| Working set | 72 of 72 | 60 of 72 |
| Eleven long documents, all languages | 187 of 189 | not measured |
| Eight new documents with difficult wording | 440 of 495 | not measured |
| Time per document of the set | 32–68 s, integrated Radeon Vega (Ryzen 9 5900HX) | 0.2–0.5 s per half page, CPU |
| Size | 2.74 GB | 1.23 GB |
| Licence | Apache-2.0 | Apache-2.0 |

- The first run on the control set gave 53 of 54. The miss was the second occurrence of `Dal Pozzo`; it was shown as a doubtful place. After the rule was fixed, the set gives 54 of 54, so it is no longer fully independent.
- Long documents: one miss was shown as a doubt, the other is the job title `ufficiale dello stato civile`, not shown.
- Eight new documents (`be`, `en`, `it`, `ru`, `uk`): most of the 55 places that are not fully hidden are amounts whose digits are hidden while the currency word stays. The others are general words (`the`, `Unit`, `нотариус`), and one name that was shown as a doubt. These documents were used to improve the rules, so they are not independent any more.
- GLiNER2 was tested **without** our rules for email, documents, addresses, numbers in words and repetitions. Most of its misses are exactly there; with the rules the result should be higher, but this has not been measured yet.
- Other programs with local models were also running on the measurement laptop, so the time is overstated and fluctuates. Not checked on the target Radeon 780M.
- The sets are small: they are grounds for a choice, not confirmation of the Q1 threshold. The large set from M0-T2 is needed.

## What we learned

- Having the model list dates and numbers is useless: the rules find them. A short answer sped up the work roughly threefold.
- The model can get stuck in a repetition loop. The answer is limited in length, and a page with an unusable answer is split in half.

## Reading scans for 0.4.0, measured on 29.12.2026

What to ship, about 244 MB more than 0.3.0. All of it is Apache-2.0 and runs in the ONNX Runtime the program already has.

| Model | Size | What it buys |
|---|---|---|
| PP-DocLayoutV4 | 137 MB | blocks, reading order, columns, tables, stamps, page geometry in one pass. Without it columns and stamps are mixed into the text |
| PP-OCRv6_small_rec_cyrillic | 12.5 MB | reads every line |
| PP-OCRv6_medium_rec_cyrillic | 63 MB | reads only the lines the small one is unsure of |
| UVDoc grid v1 | 32 MB | flattens photos; never used on flat scans, it damages them |
| no model | 0 | cells of tables: from the ruling lines, or from white gutters when there are none |

PP-OCRv6_small_det and latin_PP-OCRv5_mobile_rec stay; cyrillic_PP-OCRv5_mobile_rec stays as a second witness for digits. A letter can only come from the pixels of a known line, so nothing is invented; a line nobody could read stays as a picture, so nothing is lost.

### Readers on hard lines

240 random lines of the public set `metrika-labs/ru-ocr-benchmark-hard` (Russian only, made by the authors of the PP-OCRv6 Cyrillic readers).

| Reader | Letters wrong | Lines without an error |
|---|---|---|
| cyrillic_PP-OCRv5_mobile_rec (0.3.0) | 17.7 % | 36 % |
| small | 5.3 % | 62 % |
| medium | 4.0 % | 73 % |
| small, then medium for lines below 0.95 (27 % of these lines) | **3.9 %** | 69 % |

Confidence can be trusted: letters wrong in lines of the small reader are 0.6 % at 0.98 and above, 3.8 % at 0.95–0.98, 11 % at 0.85–0.95 and 23–54 % below 0.85. Hence the limits: below 0.95 the medium reader is asked, below 0.85 the line stays a picture.

CPU seconds on one thread for 12 lines: old 1.2, small 2.3, medium 16.0. One page: layout 3.5, line finder 1.7.

**Both new readers need the line padded with zeros on the right to twice its width** (at least 640). Without it they silently drop letters; this is why the medium one looked useless in the test for 0.2.0.

**Confidence does not protect numbers.** `05.07.2024` under a stamp was read as `0.07.2024` at 0.98. Two remedies: fade coloured ink before reading (paper to white, then the brightest channel), and let the old reader read every line with digits too. On 74 of the public lines that have digits, wrong numbers nobody noticed fell from 4 to 1; 20 lines were marked doubtful, 8 of them really wrong. A small sample.

### Whole pages

13 invented documents of `tests/tools/corpus` (ru, be, uk, en, it), first page of each. The recipe was fixed on an earlier text of these documents; the numbers are from the text written afterwards, not used for any correction. The layouts are the same. Printed letters only; Latin and Cyrillic letters that look the same count as equal; the order of blocks is not judged. Before = a build of 29.12.2026 whose reader of scans is that of 0.3.0. It is compared on the documents of one page, where both read exactly the same. The run on scans was stopped after 10 of 13 pages: referral, report and supplement are missing there.

| Kind | Pages | Letters wrong | Median | Worst page | Missing numbers | Before, one-page documents | Now, the same |
|---|---|---|---|---|---|---|---|
| scan, 200 dpi | 10 | 0.88 % | 0.18 % | 5.7 % | 1 of 245 | 3.9 % | 1.4 % (6 documents) |
| phone photo | 13 | 0.87 % | 0.10 % | 7.9 % | 0 of 328 | 6.9 % | 1.2 % (8 documents) |
| rough phone photo | 13 | 0.86 % | 0.41 % | 5.2 % | 2 of 328 | 23.6 % | 1.1 % (8 documents) |

The worst page is always the list of marks without vertical rules, and its number is too high: of its 164 pieces of text on the photos 152 were read word for word, most of the rest are entries of several lines that the scorer does not put together. One line under the stamp was really wrong.

Tables with rules: every cell found in the diary (50), contract (12), English agreement (17) and supplement (93 and 93); the Italian and medical tables are off by one or two cells on some variants (supplement on a scan: the earlier text). Tables without vertical rules: the body is right, the header splits.

### Vision models, tried and not shipped

Through llama-server on the integrated Radeon (Renoir) of a shared, busy machine. PaddleOCR-VL reads block by block after the same layout, the others the whole page. Letters wrong, look-alikes counted as errors here; numbers of the recipe on the same pages for comparison.

| Page | PaddleOCR-VL-1.8 | LightOnOCR-3-0.8B | The recipe |
|---|---|---|---|
| letterhead be and ru, scan | 1.46 % | 1.19 % | 1.00 % |
| diary table ru, scan | not scored | 6.54 % | 0.54 % |
| diploma uk and en, scan | 12.44 % | 0.31 % | 1.26 % |
| contract it and en, photo | 0.00 % | 0.00 % | 0.00 % |
| contract uk, poor scan | 0.43 % | not run | 0.72 % |
| letterhead, blurred photo | 2.55 % | 100 %, called the page a picture | 3.47 % |
| letterhead, bad photocopy | 3.10 % | 2.10 % | 3.01 % |
| diary table, pale | 1.07 % | 0.90 % | 1.52 % |
| contract uk, bad photocopy | 7.20 % | 4.68 % | 3.96 % |
| Time per page | 29–45 s | 32–59 s | see the CPU table |
| Added size | 1096 MB | 1019 MB | 244 MB |

- On letters alone they are often as good as the recipe, on some bad pages better. The reason not to ship them is how they fail: fluent text and no sign of a mistake. PaddleOCR-VL returned only the second line of a two-line block and turned the surname `Вырвіч` into `Bupain`. LightOnOCR-3 left out the heading of the diary with a date and a number, wrote `Инструкция` for `Инструктаж`, and returned nothing for the blurred photo.
- PaddleOCR-VL writes Belarusian `ў` as `й` and `і` as `и`.
- Qwen3.5-4B with its own vision (672 MB on top of the shipped model), one page only: 148 s, 2.37 %, the footer line lost, a letter of a surname changed.
- llama-server files the answer of LightOnOCR-3 under reasoning and returns an empty text unless started with `--reasoning-format none`.

By their model cards only, not tried: MiniCPM-OCR (Chinese and English), Surya 2.5 (OpenRAIL licence), SLANeXt (368 MB per kind of table), GLM-OCR. PP-OCRv6_medium_rec without the Cyrillic training is useless here. RT-DETR-L_wired_table_cell_det (129 MB) found the right number of cells in all five of our own tables, but the ruling lines give the same for nothing.

### What is not known

- Handwriting in all test pages is made with fonts, and it is read well. Real cursive was not tested. Neither were real scans of real documents.
- The numbers come from a Python prototype, not from the program.
- The second witness for digits was measured on single lines only; it is not part of the whole-page numbers.
- Print under a black stamp is often not read, and fading does not help there; the picture of the stamp shows it.
- A line can be missed by the line finder with no low confidence anywhere. The program has to compare the ink of a block with the lines it read.
- The header of a table without rules splits into several rows.
- Speed on the target laptop was not measured. Peak memory of the prototype on one page was 1.1 GB, Python included.

## Reading scans in 0.2.0, measured on 29.12.2026

Letter errors of the reading models alone, in percent, on synthetic pages: clean / poor. Lines were found by PP-OCRv6_small_det. This is the model without the program's own steps (rotation, deskewing, choice of alphabet).

| Model | Size | ru | be | uk | en | it |
|---|---|---|---|---|---|---|
| cyrillic_PP-OCRv5_mobile_rec (used) | 8.0 MB | 2.2 / 2.7 | 0.4 / 4.3 | 0.5 / 4.9 | 0.0 / 0.7 | 0.0 / 3.9 |
| latin_PP-OCRv5_mobile_rec (used) | 8.0 MB | – | – | – | 0.0 / 0.5 | 0.0 / 0.9 |
| PP-OCRv6_small_rec_cyrillic | 12.5 MB | 2.3 / 2.9 | 0.4 / 1.1 | 0.2 / 1.4 | 0.2 / 4.5 | 0.8 / 7.7 |

The whole program on the same pages: clean ru 0.2, be 0.4, uk 0.2, en 0.0, it 0.0; poor ru 1.5, be 3.3, uk 6.1, en 0.2, it 0.6. One page per language and quality; no real scans.

PP-OCRv6_medium_rec_cyrillic was tried too, without the padding it needs, and dropped; see above. Tesseract was tried and gave nothing on poor scans.

## Performance and heat, 29.12.2026

Ryzen 9 5900HX with integrated Radeon Vega, not the target laptop. Other programs kept all cores busy, so **watts and temperature could not be measured**: the processor stood at its power limit all the time. Processor time of our own process is comparable, waiting time only roughly.

Reading an invented scanned contract, three rounds, the Word files are byte for byte the same in all rows:

| | Processor time, s | Waiting, s |
|---|---|---|
| 0.3.1: 8 threads that spin while they wait | 89 / 95 / 133 | 19 / 20 / 46 |
| fast: 4 threads that sleep while they wait | 30 / 39 / 47 | 21 / 23 / 33 |
| balanced | 26 / 38 / 42 | 30 / 45 / 44 |
| cool | 28 / 36 / 41 | 46 / 72 / 70 |

- These numbers were taken before fast got its rest of 10 %.
- The model, two short documents, one run: 0.3.1 154 s, fast 143 s, the same findings. The difference is within the noise.
- The model in 0.4.0, three short invented documents, one run on a busy computer: fast 45 s, balanced 50 s, cool 63 s, with the same report on findings.
- About 85-90 % of the model's time is writing the answer, so a shorter answer is what saves most. The common beginning of the request is already read only once.
- Guessing the answer ahead from the page (`--spec-type ngram-simple`) gives the same answer but was slower: 4.4-5.0 against 6.4 tokens a second, one run each. This model has to go back to a saved state after a wrong guess.
- Without the store of earlier requests (`--cache-ram 0`) the server took 497 MB after three pages instead of 843 MB after three other pages, and the common beginning was still reused.
