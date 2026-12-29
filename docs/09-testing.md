# Testing

| Set | Contents | Location |
|---|---|---|
| Synthetic | `corpus.json` (working set) and `control.json` (control set): a made-up document per language with labelled answers; a contract as PDF and as a scan | `tests/fixtures/synthetic` |
| Private | The owner's samples | local only, `SHIRMA_PRIVATE_SAMPLES` |

A tricky set (names that are ordinary words, instructions for the model inside the text) is not made yet.

## On every push (`ci` workflow)

`cargo test` on Ubuntu 24.04 and Windows Server 2022, formatting and clippy on Linux. The window crate is not part of the default build, so it is not covered here. The tests check, among other things:

- **Rules.** Every exact number of the set is hidden; no digit survives except structure and laws.
- **No leak.** After hiding, nothing of the original is left in any part of a test file or in part names.
- **Round trip.** Hide → restore without translation → the original text, on both sets.
- **Changed translation.** Another transliteration, date and number formats, grammatical cases, merged and lost paragraphs: each is corrected or shown.
- **The journey.** The commands of the window with a stand-in for the model.
- **Updates.** Only a signed newer release is accepted, every byte of the installer is checked.

## By hand

- **Recall by language.** `shirma-cli bench <set.json>` with the real model. A finding counts only if all its letters and digits are hidden. Results are in [Models](12-models.md).
- **Windows.** The `windows-check` workflow on Windows Server 2025 without a graphics card, user folders with a Cyrillic name and a space: silent installation of an earlier version, the update button, then, with outgoing connections blocked by the firewall, a PDF there and back and a scan. The file with mocks stands in for a translation.

## Not automated yet

- Comparison of rendered pages with the original.
- Killing the process halfway. Resuming is not built.
- Recall as a gate for a release.

## Before release 1.0

A clean Windows 11: installation by double click without the internet, shortcut, full path, update from the previous version with cases preserved, uninstallation. Then the same on the target laptop, measuring time per page, memory and noise. *Not done yet.*
