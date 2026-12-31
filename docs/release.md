# Release and Operations

This document describes the MVP release, startup, recovery, safety boundaries, and supported operational limits.

For the end-to-end operating workflow (capture, extraction, proposal review, governed
query, and maintenance), see `docs/usage.md`.

## Install

Build from source with a stable Rust toolchain, Node.js, npm, and Git available:

```bash
bash scripts/package.sh
```

The release artifact is the installable directory `target/release`, which holds the executable
`target/release/llmcorpus` and the frontend bundle in `target/release/frontend/dist`. The
executable embeds the SQL schemas and the OpenAPI schema; the frontend bundle is served from
disk. Install by copying the directory. For a portable copy, record the checksum of the
executable before installation:

```bash
shasum -a 256 target/release/llmcorpus
```

The daemon resolves the bundle in this order: the `LLMCORPUS_FRONTEND_DIR` environment variable,
then `frontend/dist` next to the executable, then the repository layout used during development,
then `frontend/dist` below the working directory. A missing bundle never stops the daemon: the
API keeps working and the browser receives a page that explains how to build and install the
bundle.

## Initialize and run

The first run happens in the browser. Start the daemon and open the setup page:

```bash
llmcorpus
```

The setup page creates the Knowledge Base, initializes its Git work tree, writes
`llmcorpus.toml`, generates a mode-0600 API token at `<runtime-home>/api-token`, and
opens the embedded-schema SQLite index. The daemon binds the Knowledge Base in process
and records the bound path so that the next launch resumes it.

Scripts, CI, and remote starts use the command line instead. The Knowledge Base must be
inside an existing Git work tree:

```bash
git init /path/to/knowledge
llmcorpus init --path /path/to/knowledge --runtime-home /path/to/runtime
export LLMCORPUS_TOKEN="$(cat /path/to/runtime/api-token)"
llmcorpus daemon --path /path/to/knowledge
```

The API binds only to the configured loopback address. Every authenticated request except `/healthz` requires the bearer token.

## Inspect, diagnose, and rebuild

- `llmcorpus status --path /path/to/knowledge [--json]` reports schema, daemon identity, and index readiness.
- `llmcorpus doctor --path /path/to/knowledge [--json]` checks configuration, index/schema compatibility, daemon lock, Git, model endpoint, and WebDAV reachability.
- `llmcorpus rebuild-index --path /path/to/knowledge [--json]` reconciles Raw, Chunk, Source, extraction, and knowledge projections from Git-authoritative files and cached evidence.
- `POST /api/v1/index/rebuild` rebuilds the knowledge index when the daemon is running.

Runtime schema and application schema changes are explicit. A newer or unsupported schema refuses to start rather than silently migrating or guessing.

## Recovery and interruption

Starting the daemon acquires the exclusive runtime lock, refuses a second daemon for the same runtime, rebuilds derived knowledge indexes, and resumes queued work through replay-safe state machines. Stopping at ingestion, extraction, proposal, or index-update boundaries is safe: completed work is deduplicated by Stable ID and content hashes; partially completed work resumes without creating a duplicate authority record or Git commit. Applied proposals replay as already applied rather than committing again.

If an index becomes inconsistent or is deleted, stop the daemon and run `llmcorpus rebuild-index`. SQLite, search, graph, task, residency observations, and query projections are local derivatives. Markdown, YAML, manifests, proposals, and Git history remain authoritative.

## Backup boundaries

Back up the Git repository, including `llmcorpus.toml`, Markdown, YAML, and manifests, to a trusted remote. Back up WebDAV objects independently as the immutable Original Raw archive. A runtime-home copy is useful for one-device recovery but is not a substitute for either authority:

- runtime SQLite and projections are rebuildable;
- the raw-blob cache is recoverable from WebDAV;
- the API token is device-local and should be rotated rather than copied broadly;
- the device identity is device-local and must be preserved on the same device.

Take filesystem copies while the daemon is stopped. Do not copy a live SQLite database as a backup.

## Sensitivity policy

Content is classified `local-only`, `private`, or `public` from most to least sensitive. `sensitivity.max_searchable` is the default ceiling for search, graph, API query parameters, model retrieval, and response payloads. A caller cannot widen its request beyond that configured ceiling. Inactive lifecycle states and content outside the policy remain excluded.

`sensitivity.intercept_patterns` stops matching Source content before model dispatch. Model prompts and extraction records store hashes and bounded audit metadata rather than exposing intercepted evidence. Tool invocation records include argument summaries, result hashes and sizes, authorization scope, timing, and errors, not full tool results. Keep tracing output on a local, access-controlled destination.

The Governed Query Agent executes only tools enabled in `llmcorpus.toml`. Disabled tools are denied before execution and audited. Authorized calls are bounded by tool count, timeout, result size, Retrieval Bundle size, output-token limit, sensitivity, and active-lifecycle filters. `web_fetch`, `read_local_file`, and `read_user_upload` cannot be enabled in the MVP.

## Git synchronization

Git synchronization is disabled by default. When enabled, it performs fetch-only fast-forward advancement on the configured branch; `auto_push = true` is invalid. A dirty work tree is not advanced. A divergent remote creates a local backup branch and remains visible as `diverged`; there is no automatic merge, rebase, semantic resolution, or push. Retryable failures persist their next attempt time and eventually reach `dead_letter` for human diagnosis.

## WebDAV and Raw residency

Original Raw artifacts are immutable and content-addressed. `active` and `pinned` Raws remain resident subject to configured synchronization; `archived` Raws can become remote-only on working devices while their manifests, metadata, Source Page, Chunk projections, citations, and reading views remain available. A restore request triggers a bounded, hash-verified download and is cleared only after verified installation. Missing, corrupt, oversized, or unavailable objects produce explicit controlled states and never silently replace authority.

## Known MVP limits

- The release is built locally; there is no auto-update, installer, or public distribution channel.
- Query tools cannot fetch the web, read arbitrary local files, or read user uploads.
- The model endpoint must be local and OpenAI-compatible; unavailable or malformed model output retries under bounded policy and then dead-letters.
- Git is a transport and history authority, not a semantic merge engine. Human review resolves divergent authority.
- Runtime data is not synchronized; it is intentionally device-local and rebuilt from Git/WebDAV authority.
- Performance is verified against a 100-Source FTS fixture with the platform and CPU-parallelism baseline recorded under `target/performance/search-baseline.json`; larger corpora require a new baseline.
