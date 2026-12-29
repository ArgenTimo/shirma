# Shirma

A program for Windows (and Linux) that prepares a confidential document for translation in an external service.

1. **Hide data.** The program finds names, addresses, numbers, amounts and companies in the document and replaces them with plausible made-up ones. Everything happens on the computer, without the internet.
2. The person translates the resulting file wherever they like, for example in ChatGPT.
3. **Restore data.** The program puts the real data into the translation and produces a Word file with the formatting of the original.

Input: Word (`.docx`) and PDF, scans included. Output: Word only. Languages: Belarusian, Russian, Ukrainian, English, Italian, in any direction.

**Status:** in development, version 0.2.0. Word, PDF with text, scans, restoring data into the translation and, on Windows, updating with a button all work. Checked on Linux and on Windows Server 2025, not yet on an ordinary Windows 11. One document is processed at a time; a queue of files is planned next.

A guide for the user, in Russian: [docs/guide.ru.md](docs/guide.ru.md). For developers: start with [docs/00-overview.md](docs/00-overview.md); the work plan is in [docs/10-roadmap.md](docs/10-roadmap.md).

> No program finds confidential data with a one hundred percent guarantee. That is why, before saving, the person always sees what is hidden and can correct it, and must decide about every doubtful place.
