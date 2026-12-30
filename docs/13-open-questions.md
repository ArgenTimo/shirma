# Open questions

| Question | Who decides | By |
|---|---|---|
| Default transliteration rules: each country's passport rules? | the user | M3-T3 |
| Repository licence | owner | overdue: the repository is public |
| Old `.doc` files: convert them with an installed Word or LibreOffice, as first planned, or keep asking to save as `.docx`? Today the program asks | owner | 1.0 |
| Finished cases lose their heavy parts by themselves (page pictures after 30 days, more above 1 GiB), but the replacement table stays until "Delete". Should it also go by itself? | owner | 1.0 |
| Accept [ADR-006](adr/README.md), the recognition models already in use? | owner | 1.0 |
| On Linux, keep the key in a system store (Secret Service), as first planned? Today it is a plain file with mode 0600 | owner | 1.0 |
| Should the program check the sha256 of the language model at the first start? Today it only checks that the file exists | owner | 1.0 |
| Which llama.cpp build goes into the Linux program? The present one is not pinned and differs from Windows, see `models.lock.json` | owner | next Linux build |
| Warn that a person can be recognised from the meaning of the text, and that the finished translation holds real data? First planned, not in the program | owner | 1.0 |

## Resolved

- We do not hide the numbers and dates of laws (owner's answer, 29.12.2026).
