# Models

Versions, sources, licences and checksums are in [`models.lock.json`](../models.lock.json).

| Model | Role | In 0.2.0 |
|---|---|---|
| Qwen3.5-4B Q4_K_M | finding data; translating job titles and words for numbers | yes |
| PP-OCRv6_small_det | finding lines on a scan | yes |
| cyrillic_PP-OCRv5_mobile_rec | reading lines: Cyrillic and basic Latin | yes |
| latin_PP-OCRv5_mobile_rec | reading lines in Latin script and long numbers | yes |
| GLiNER2 PII multi | fast search, [ADR-003](adr/README.md) | no, only measured |

## Finding data, measured on 29.12.2026

Two sets of made-up documents, one per language: `corpus.json` (the rules were tuned on it) and `control.json` (written before the first run; the rules were not fitted to it, except for one fix below). A finding counts if all its letters and digits are hidden. The first column was measured with the code of 0.2.0.

| | Qwen3.5-4B Q4_K_M + rules | GLiNER2 PII multi + "any digit" |
|---|---|---|
| Control set | **54 of 54** | 48 of 54 |
| of which Belarusian | 11 of 11 | 10 of 11 |
| Working set | 67 of 72 | 60 of 72 |
| Time per document of the set | 32–68 s, integrated Radeon Vega (Ryzen 9 5900HX) | 0.2–0.5 s per half page, CPU |
| Size | 2.74 GB | 1.23 GB |
| Licence | Apache-2.0 | Apache-2.0 |

- The first run on the control set gave 53 of 54. The miss was the second occurrence of `Dal Pozzo`; it was shown as a doubtful place. After the rule was fixed, the set gives 54 of 54, so it is no longer fully independent.
- Working set: Belarusian 12 of 12, Russian 19 of 19, Ukrainian 12 of 13, English 13 of 14, Italian 11 of 14. In two misses only `Mr` and `року` stay visible. The three Italian ones are real: two names, shown as doubts, and one job title, not shown; one Italian page was marked as unchecked.
- GLiNER2 was tested **without** our rules for email, documents, addresses, numbers in words and repetitions. Most of its misses are exactly there; with the rules the result should be higher, but this has not been measured yet.
- Other programs with local models were also running on the measurement laptop, so the time is overstated and fluctuates. Not checked on the target Radeon 780M.
- The sets are small: they are grounds for a choice, not confirmation of the Q1 threshold. The large set from M0-T2 is needed.

## What we learned

- Having the model list dates and numbers is useless: the rules find them. A short answer sped up the work roughly threefold.
- The model can get stuck in a repetition loop. The answer is limited in length, and a page with an unusable answer is split in half.

## Reading scans, measured on 29.12.2026

Letter errors of the reading models alone, in percent, on synthetic pages: clean / poor. Lines were found by PP-OCRv6_small_det. This is the model without the program's own steps (rotation, deskewing, choice of alphabet).

| Model | Size | ru | be | uk | en | it |
|---|---|---|---|---|---|---|
| cyrillic_PP-OCRv5_mobile_rec (used) | 8.0 MB | 2.2 / 2.7 | 0.4 / 4.3 | 0.5 / 4.9 | 0.0 / 0.7 | 0.0 / 3.9 |
| latin_PP-OCRv5_mobile_rec (used) | 8.0 MB | – | – | – | 0.0 / 0.5 | 0.0 / 0.9 |
| PP-OCRv6_small_rec_cyrillic | 12.5 MB | 2.3 / 2.9 | 0.4 / 1.1 | 0.2 / 1.4 | 0.2 / 4.5 | 0.8 / 7.7 |

The whole program on the same pages: clean ru 0.2, be 0.4, uk 0.2, en 0.0, it 0.0; poor ru 1.5, be 3.3, uk 6.1, en 0.2, it 0.6. One page per language and quality; no real scans.

PP-OCRv6_medium_rec_cyrillic (62.8 MB) was tried too; its numbers are not recorded. Tesseract was tried and gave nothing on poor scans.
