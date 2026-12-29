# Testing

| Set | Contents | Location |
|---|---|---|
| Synthetic | Made-up contracts, certificates, powers of attorney, court decisions in 5 languages with labelled answers | repository |
| Tricky | Cut words, tracked changes, hidden text, names that are ordinary words, data in headers and footers, instructions for the model inside the text | repository |
| Private | The owner's samples | local only |

## Automatic

- **Recall by type and language.** A finding counts only if all its letters and digits are hidden. Falling below the Q1 threshold stops the release.
- **No leak.** Unpack the finished file and search for any original in any part.
- **Round trip.** Hide → restore without translation → the file matches the original.
- **Changed translation.** A set of distortions: grammatical cases, transliteration, date and number formats, merged paragraphs, missing lines. Each is either corrected or shown.
- **Appearance.** Comparison of rendered pages through LibreOffice.
- **Failure.** Kill the process halfway, resume.
- **Network off.** The full path works.

Fast tests run on every push on Linux and Windows in parallel. The check with the model is a separate job: the set is divided into independent parts.

## Manual, before release

A clean Windows 11: installation by double click without the internet, shortcut, full path, update from the previous version with cases preserved, uninstallation. Then the same on the target laptop, measuring time per page, memory and noise.
