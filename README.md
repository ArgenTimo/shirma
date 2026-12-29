# Shirma

A program for Windows (and Linux) that prepares a confidential document for translation in an external service.

1. **Hide data.** The program finds names, addresses, numbers, amounts and companies in the document and replaces them with plausible made-up ones. Everything happens on the computer, without the internet.
2. The person translates the resulting file wherever they like, for example in Claude.
3. **Restore data.** The program puts the real data into the translation and produces a Word file with the formatting of the original.

Input: Word and PDF. Output: Word only. Languages: Belarusian, Russian, Ukrainian, English, Italian, in any direction.

**Status:** in development, version 0.2. Word, PDF with text, scans, restoring data into the translation and updating with a button all work. Start with [docs/00-overview.md](docs/00-overview.md); the work plan is in [docs/10-roadmap.md](docs/10-roadmap.md).

> No program finds confidential data with a one hundred percent guarantee. That is why, before saving, the person always sees what is hidden and can correct it.
