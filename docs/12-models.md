# Models

## Measurement of 29.12.2026

Two sets of made-up documents, one per language: `corpus.json` (the rules were tuned on it) and `control.json` (written before the run; the rules were not fitted to it, except for one fix below). A finding counts if all its letters and digits are hidden.

| | Qwen3.5-4B Q4_K_M + rules | GLiNER2 PII multi + "any digit" |
|---|---|---|
| Control set | **53 of 54** | 48 of 54 |
| of which Belarusian | 11 of 11 | 10 of 11 |
| Working set | all five languages not re-measured on the latest version; Russian 19 of 19 | 60 of 72 |
| Time per half page | 17–52 s, integrated Radeon Vega (Ryzen 9 5900HX) | 0.2–0.5 s, CPU |
| Size | 2.74 GB | 1.23 GB |
| Licence | Apache-2.0 | Apache-2.0 |

- The only miss on the control set, the second occurrence of `Dal Pozzo`, was shown by the program as a doubtful place. After the rule was fixed, Italian is 12 of 12.
- GLiNER2 was tested **without** our rules for email, documents, addresses, numbers in words and repetitions. Most of its misses are exactly there; with the rules the result should be higher, but this has not been measured yet.
- Other programs with local models were also running on the measurement laptop, so the time is overstated and fluctuates. Not checked on the target Radeon 780M.
- The sets are small: they are grounds for a choice, not confirmation of the Q1 threshold. The large set from M0-T2 is needed.

## What we learned

- Having the model list dates and numbers is useless: the rules find them. A short answer sped up the work roughly threefold.
- The model can get stuck in a repetition loop. The answer is limited in length, and a page with an unusable answer is split in half.

## Others

| Model | Role | Status |
|---|---|---|
| PP-OCRv6 + a Cyrillic variant | scans | M5-T1 |
| PP-DocLayoutV4 (ONNX) | page analysis | M5-T2 |
