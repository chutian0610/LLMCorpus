# Use explicit daemon identity, versioned startup, single-binary releases, and core test gates

The daemon uses its own configured Git author and committer, such as `LLMCorpus Daemon <daemon@local>`, for automatic ingestion commits. Human-approved proposal commits record `proposal_id` and `approved_by` metadata without impersonating a human author.

`llmcorpus init` interactively selects the Knowledge Base path, checks Git, creates standard directories, writes `llmcorpus.toml`, initializes SQLite, generates a loopback token, builds the empty index, and verifies embedded frontend assets. Configuration files, manifests, and databases carry schema versions. Incompatible versions require an explicit migration or upgrade command; the daemon refuses to run silently with mismatched schemas.

Release builds run lint and tests, build the frontend, compile the Rust binary in release mode, embed frontend assets and migrations, and publish the executable with a checksum and version manifest. The first release has no auto-update or public distribution. Core coverage must include Markdown/YAML validation, hash deduplication, Raw state transitions, Chunk Manifest stability, citation validation, Proposal apply/reject, SQLite rebuilds, daemon crash recovery, and API authentication.
