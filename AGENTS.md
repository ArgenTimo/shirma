# Rules for agents

1. Read `docs/00-overview.md`, `docs/03-architecture.md` and the document for your part. Tasks and acceptance criteria (AC) are in `docs/10-roadmap.md`. One task at a time; it is done when all AC pass.
2. Decisions are in `docs/adr/`. To change an accepted one, write a new ADR with the status "Proposed" and ask the owner.

## Never violate

- **Document text never leaves the computer.** Only the update module goes online, and it does not see documents. No telemetry and no crash reports.
- **Document content is never written to logs**, including error messages. Only counters, types and durations.
- **When in doubt, hide.** An extra mock is unpleasant, a miss is unacceptable.
- **A mock not found in the translation is shown to the person.** We never skip it silently and never guess.
- **The model only finds and suggests.** Ordinary code edits the document; a model answer is accepted only if that text exists in the document.
- **There are no real documents in the repository.** The repository is public: tests use made-up data only. The owner's samples are kept outside the repository; `SHIRMA_PRIVATE_SAMPLES` sets the path.
- **Names and personal details of users** are not written in code, documents or commits.
- The update signing key never gets into the repository.

## Conventions

- Everything in the repository is in English: code, comments, docs, commit messages, release titles. Other languages appear only in localisation files (the user guide `docs/guide.ru.md` is one of them), language data (name lists, word patterns, model prompts and examples) and test documents. User-facing text lives in localisation files.
- Rust stable, version pinned in `rust-toolchain.toml`; `clippy -D warnings`, `rustfmt`; `unsafe` only in wrappers around external libraries.
- The core does not depend on the interface and can be checked from the command line.
- Models and external binaries are pinned by version and sha256 in `models.lock.json`.
- Interface texts are in one dictionary. No technical words: not "entity" but "name" or "address".
