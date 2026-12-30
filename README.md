# Shirma

A program for Windows (and Linux) that prepares a confidential document for translation in an external service.

1. **Hide data.** The program finds names, addresses, numbers, amounts and companies in the document and replaces them with plausible made-up ones. Everything happens on the computer, without the internet.
2. The person translates the resulting file wherever they like, for example in ChatGPT.
3. **Restore data.** The program puts the real data into the translation and produces a Word file with the formatting of the original.

Input: Word (`.docx`), PDF, scans included, and pictures (jpg, png, tif, bmp, webp). Output: Word only. Languages: Belarusian, Russian, Ukrainian, English, Italian, in any direction.

**Status:** in development, version 0.4.5. Digital PDF, scans, photos and pictures become Word pages that look like the original; the person compares every page before anything is hidden. Checked on invented documents only, on Linux, Windows Server 2025 and Windows 11 for ARM; files were checked with the validator of the Open XML SDK, not opened in Microsoft Word itself. One document is processed at a time.

A guide for the user, in Russian: [docs/guide.ru.md](docs/guide.ru.md). For developers: start with [docs/00-overview.md](docs/00-overview.md); the work plan is in [docs/10-roadmap.md](docs/10-roadmap.md).

> No program finds confidential data with a one hundred percent guarantee. That is why, before saving, the person always sees what is hidden and can correct it, and must decide about every doubtful place.
