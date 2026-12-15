# Use a Rust monorepo with a local runtime boundary

The long-running daemon, API, worker loop, and CLI are implemented in Rust. The repository uses a small Cargo workspace: `crates/core` contains domain types, schema validation, and parse/serialize rules; `crates/server` contains the daemon, HTTP API, workers, and CLI in one binary. The frontend remains a separate TypeScript package whose production assets are embedded by the server binary.

Git stores authoritative knowledge text and manifests under `wiki/`, `sources/`, `areas/`, `disputes/`, `relationships/`, `proposals/`, `extractions/`, `raw/`, and `chunks/`. The ignored `raw-inbox/` is the manual drop zone for new Original Raw files. SQLite databases, blob caches, logs, runtime tokens, and task state live in the OS runtime home and are not synchronized as authoritative state.

The daemon uses a single-instance file lock, SQLite WAL mode, startup reconciliation, graceful shutdown, and idempotent retry keyed by Stable IDs. Non-sensitive configuration is stored in Git as `llmcorpus.toml`; credentials are supplied by environment variables or the OS keyring. Local models use an OpenAI-compatible endpoint only. Release artifacts embed frontend assets and database migrations in the `llmcorpus` executable.
