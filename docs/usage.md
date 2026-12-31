# Operating LLMCorpus

This guide covers the day-to-day workflow: capturing evidence, promoting it into
knowledge, asking questions, and keeping the corpus healthy. For installation,
startup, recovery, and safety boundaries, see `docs/release.md`.

## 1. The pipeline in one picture

```
Obsidian clipping (.md)
        │  copy into raw-inbox/
        ▼
Raw ──► Chunk ──► Source          immutable evidence, content-addressed
                  │
                  │  local model extraction
                  ▼
        Candidate Assertion / Candidate Relationship
                  │
                  │  human review through a Change Proposal
                  ▼
        Assertion / Wiki Page / Relationship Record
                  │
                  ├──► search, graph, reading views
                  └──► Governed Query Agent (read-only)
```

Two rules govern the whole system:

- **Markdown, YAML, manifests, and Git history are the authority.** SQLite, FTS5,
  the knowledge graph, and the query projections are derived caches that can be
  rebuilt at any time.
- **Only an approved Change Proposal writes knowledge.** The query path, the
  extraction path, and the UI never mutate authoritative records directly.

## 2. Prerequisites

- A stable Rust toolchain, Node.js, npm, and Git.
- A local OpenAI-compatible model endpoint. The default configuration points at
  `http://127.0.0.1:11434/v1` (Ollama). The endpoint **must** be local; the
  configuration refuses a non-local or non-HTTP endpoint.
- A Git work tree for the Knowledge Base. `llmcorpus init` refuses to run
  outside one.

## 3. Build

```bash
bash scripts/package.sh
```

The release artifact is the directory `target/release`: the executable
`target/release/llmcorpus` and the frontend bundle in
`target/release/frontend/dist`. The daemon serves the bundle from disk, so the
two have to stay together; copy the whole directory when you install it.

During development the daemon finds the bundle in the repository instead, so
`cargo run --bin llmcorpus` works from a checkout that has run
`npm run build --prefix frontend` at least once. `LLMCORPUS_FRONTEND_DIR`
overrides the lookup when the bundle lives somewhere else.

## 4. Create or open a Knowledge Base

```bash
llmcorpus
```

`llmcorpus` without a subcommand starts the daemon. When no Knowledge Base is bound it
serves the setup page at `http://127.0.0.1:7430`. The page asks for two things:

- the Knowledge Base path, an absolute directory that holds the authority,
- the local model endpoint, an OpenAI-compatible URL on the loopback interface.

After you check the path, the page reports whether the directory exists, whether it is
inside a Git work tree, and whether it is writable. Creating the Knowledge Base
initializes the Git work tree when it is missing and then creates the authority
directories (`areas/`, `chunks/`, `disputes/`, `extractions/`, `proposals/`, `raw/`,
`raw-inbox/`, `relationships/`, `sources/`, `wiki/`), writes `llmcorpus.toml`, generates
a mode-0600 API token at `<runtime-home>/api-token`, records the device identity at
`<runtime-home>/device-id`, and opens the runtime SQLite index. `raw-inbox/` is
git-ignored on purpose: it is a staging area, not authority.

The daemon binds the Knowledge Base in process and hands its API token to the browser,
so the page you are looking at becomes the ordinary application. The daemon records the
bound path in its own state directory and resumes the same Knowledge Base on the next
launch.

The default runtime home of a new Knowledge Base is derived from its path, because two
Knowledge Bases that shared one runtime home would share one SQLite index, one API
token, and one device identity. It lives under `~/.local/state/llmcorpus/runtimes/`.

For scripts, CI, and remote starts the command line still works, and it runs the same
initialization as the setup page:

```bash
git init /path/to/knowledge
llmcorpus init --path /path/to/knowledge --runtime-home /path/to/runtime
```

## 5. Configure `llmcorpus.toml`

| Section | What to change |
| --- | --- |
| `[runtime]` | `api_bind` (default `127.0.0.1:7430`) and `bearer_token_env` (default `LLMCORPUS_TOKEN`). The API never binds to a public address. |
| `[model]` | `endpoint` must be a local OpenAI-compatible URL; `ingestion_model` and `query_model` name the models to use. `api_key_env` names the environment variable holding the optional key. |
| `[sensitivity]` | `default` class for new content, `max_searchable` ceiling for search, graph, API parameters, model retrieval, and responses, and `intercept_patterns` that stop matching content before model dispatch. |
| `[tools.*]` | Which tools the Governed Query Agent may call. `web_fetch`, `read_local_file`, and `read_user_upload` must stay disabled in the MVP; enabling one is a configuration error. |
| `[query_agent]` | Agent bounds: `max_iterations`, `max_tool_calls`, `tool_timeout_seconds`, `evidence_bundle_max_records`, `result_size_bytes`, `max_output_tokens`. |
| `[tasks]` | Retry policy: `max_attempts`, `backoff_base_seconds`, `backoff_max_seconds`, and the stability checks that gate automatic ingestion. |
| `[git_sync]` | Disabled by default. When enabled it performs fetch-only fast-forward advancement on `branch`; `auto_push = true` is invalid and a dirty work tree is never advanced. |
| `[webdav]` | Disabled by default. Holds the immutable Original Raw archive separately from the Git authority. |

Classes run from most to least sensitive: `local-only`, `private`, `public`.
A caller cannot widen a request beyond `sensitivity.max_searchable`.

## 6. Run the daemon

```bash
llmcorpus
```

The daemon has two modes. The unbound mode serves the setup page and nothing else. The
bound mode serves the ordinary API for exactly one Knowledge Base. The daemon resolves
the mode from an explicit `--path`, then from the binding pointer in its state
directory, and otherwise stays unbound.

`llmcorpus daemon --path /path/to/knowledge` binds that Knowledge Base directly, which
is what scripts and CI use. If `bearer_token_env` is unset or empty, the daemon falls
back to reading `<runtime-home>/api-token` directly. Starting the daemon takes the
exclusive runtime lock, rebuilds the derived index, and resumes queued work.

While it runs, the daemon performs three background passes on a timer of
`tasks.stability_interval_seconds * 2` seconds (4 seconds by default):

1. scan `raw-inbox/` for new evidence,
2. run extraction for Sources that still need it,
3. observe edited Markdown and capture it once the file content is stable.

Git synchronization runs on its own `git_sync.interval_seconds` schedule when
enabled. Tracing output goes to standard output and follows `RUST_LOG`.

## 7. Open the web UI

Browse to the `api_bind` address, `http://127.0.0.1:7430` by default. After the setup
handshake the browser holds the API token and keeps it in local storage, so a reload
does not ask for it again. A browser that has never been through the setup asks for
the token once; it is the mode-0600 file at `<runtime-home>/api-token`.

The UI covers Sources, Areas, Disputes, Chunks, Raw evidence, Ingestion tasks,
Extraction records, Search, Governed answer, Reading views, Candidate relationships,
Proposals, Quarantine, the Graph, and Sync status.

When the frontend bundle is not installed, the daemon still serves the API and
the browser shows a page that explains how to build and install the bundle.

## 8. The daily workflow

### 8.1 Capture evidence

Copy a Markdown clipping from Obsidian into `raw-inbox/`. The next background
pass turns it into a Raw manifest, a deterministic Chunk set, and a Source.
Hash deduplication makes re-scanning idempotent, so the same clipping is never
ingested twice.

To scan on demand instead of waiting for the timer:

```bash
curl -X POST http://127.0.0.1:7430/api/v1/raw-inbox/scan \
  -H "Authorization: Bearer $LLMCORPUS_TOKEN"
```

### 8.2 Extract candidates

The local model reads the Source and proposes Candidate Assertions and
Candidate Relationships. Candidates are evidence-scored drafts; they are not
knowledge. Extraction Records keep the model output, the prompt hash, and the
bounded audit metadata.

```bash
curl -X POST http://127.0.0.1:7430/api/v1/extraction/run \
  -H "Authorization: Bearer $LLMCORPUS_TOKEN"
```

### 8.3 Review and promote

Promotion happens through Change Proposals. List the pending ones, read the
diff and its citations, then approve or reject:

```bash
curl "http://127.0.0.1:7430/api/v1/proposals?status=proposed" \
  -H "Authorization: Bearer $LLMCORPUS_TOKEN"

curl -X POST http://127.0.0.1:7430/api/v1/proposals/<proposal_id>/approve \
  -H "Authorization: Bearer $LLMCORPUS_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"actor":"local-user"}'

curl -X POST http://127.0.0.1:7430/api/v1/proposals/<proposal_id>/reject \
  -H "Authorization: Bearer $LLMCORPUS_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"actor":"local-user","reason":"not supported by the citation"}'
```

An approved proposal writes the Wiki Page, Assertion, or Relationship Record
and commits it to Git. A rejected one is recorded as reviewed. Applying the
same proposal twice is a no-op.

Proposal statuses are `drafted`, `proposed`, `approved`, `applied`, `rejected`,
`failed`, and `obsolete`. Approving a rejected proposal is refused; approving
an already applied one replays as applied instead of committing again.

### 8.4 Browse the corpus

```bash
# Full-text search over pages, assertions, sources, and chunks
curl "http://127.0.0.1:7430/api/v1/search?q=kyuubi&types=wiki_page,assertion" \
  -H "Authorization: Bearer $LLMCORPUS_TOKEN"

# Bounded knowledge graph around a page
curl "http://127.0.0.1:7430/api/v1/graph?root=<page_id>&depth=2" \
  -H "Authorization: Bearer $LLMCORPUS_TOKEN"
```

The graph needs a root object id; `depth` is capped at 3 and `node_limit`
bounds the returned nodes.

`/api/v1/areas` and `/api/v1/disputes` expose the classification and conflict
views; `/api/v1/pages/{page_id}`, `/api/v1/sources/{source_id}`,
`/api/v1/chunks/{chunk_id}`, and `/api/v1/assertions/{assertion_id}` return the
reading views.

Searchable object types are `wiki_page`, `assertion`, `source_page`,
`area_page`, and `dispute_page`. Without an explicit filter, search returns
the `active` and `disputed` lifecycle statuses.

### 8.5 Ask a governed question

The Governed Query Agent is a `graph-flow` graph that answers read-only. It
calls only the tools enabled in `llmcorpus.toml` (`search`, `read_page`,
`read_source`, `read_assertion`, `inspect_chunk`, `expand_graph`,
`get_session_context`), and every call is bounded by tool count, timeout,
result size, evidence-bundle size, output tokens, sensitivity, and the
active-lifecycle filter.

```bash
curl -X POST http://127.0.0.1:7430/api/v1/query \
  -H "Authorization: Bearer $LLMCORPUS_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
        "query": "How did we decide to keep Git as the authority?",
        "session_id": "research-session-1",
        "filters": {"max_sensitivity": "private"},
        "limits": {"max_tool_calls": 8, "max_output_tokens": 1024}
      }'
```

The response is a Query Run with the answer, the citations, the tool
invocations, and the token usage. Reuse `session_id` to keep the bounded
conversation context (the daemon keeps the last five runs per session).

```bash
curl http://127.0.0.1:7430/api/v1/query/runs/<run_id> \
  -H "Authorization: Bearer $LLMCORPUS_TOKEN"
```

Confirming or correcting an answer records governed feedback:

```bash
curl -X POST http://127.0.0.1:7430/api/v1/query/runs/<run_id>/feedback \
  -H "Authorization: Bearer $LLMCORPUS_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"feedback_action":"correction","feedback_text":"The threshold is 3, not 5.","actor":"local-user"}'
```

`feedback_action` comes from a controlled vocabulary: `correction`,
`contradiction`, `new_claim`, `new_page_candidate`, `merge_candidate`,
`split_candidate`, `scope_issue`. `feedback_text` is required and must not be
empty. The response reports the stored interaction, the feedback extraction,
and the candidate proposal when the local model produced one.

### 8.6 Edit Markdown directly

You can also edit the Markdown in the Knowledge Base with your editor. The
daemon observes the change; once the content is stable it validates the edit
and turns it into a human-edit Proposal. An edit that breaks validation is
quarantined and the file is restored from `HEAD`, so the authority is never
left in an invalid state.

```bash
curl -X POST http://127.0.0.1:7430/api/v1/edits/scan \
  -H "Authorization: Bearer $LLMCORPUS_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"reason":"manual correction"}'

curl http://127.0.0.1:7430/api/v1/quarantine \
  -H "Authorization: Bearer $LLMCORPUS_TOKEN"
```

## 9. API access

- Base URL: the configured `api_bind` address.
- Authentication: `Authorization: Bearer <token>`. Only `/healthz` is open.
- Envelope: every response is `{"data": ..., "error": null}`; failures use
  `{"data": null, "error": {...}}` with a stable error code.
- Schema: `GET /api/v1/openapi.json` serves the OpenAPI 3.0 description of all
  41 endpoints, embedded in the binary.

The setup API exists only while the daemon is unbound:

| Route | Purpose |
| --- | --- |
| `GET /api/v1/setup/status` | Whether a Knowledge Base is bound |
| `GET /api/v1/setup/inspect?path=…` | Directory, Git work tree, initialization, and writability |
| `GET /api/v1/setup/session` | The setup token the browser uses |
| `POST /api/v1/setup/knowledge-bases` | Create or open a Knowledge Base and bind it |

Setup requests are answered only on the loopback interface, only for a `Host` header
that names the loopback interface, and, when they change state, only for a same-origin
`Origin` header and a JSON content type. The daemon never discloses a token once it is
bound.

## 10. Operations

```bash
llmcorpus status --path /path/to/knowledge          # schema, daemon id, index readiness
llmcorpus doctor --path /path/to/knowledge          # configuration, index, lock, Git, model, WebDAV
llmcorpus rebuild-index --path /path/to/knowledge   # reconcile derived indexes from Git authority
```

`doctor` exits non-zero when the configuration or the index is unhealthy and
reports the number of dead-letter tasks. Dead-lettered work stops after
`tasks.max_attempts` and waits for a human; inspect it through
`GET /api/v1/tasks` and re-trigger the work after fixing the cause.

The same rebuild runs while the daemon is running through
`POST /api/v1/index/rebuild`.

Backup boundaries, token rotation, and device identity are covered in
`docs/release.md`. In short: back up the Git repository and the WebDAV raw
archive; the runtime home is device-local and rebuildable.

## 11. Known limits

- Markdown only. PDF, HTML, images, and other formats are out of scope for the
  MVP.
- Local model only. No cloud dispatch, no vector retrieval, no semantic
  reranking, no GraphRAG.
- The query path cannot fetch the web, read arbitrary local files, or read user
  uploads.
- Single user, loopback only. No LAN access, no multi-user accounts.
- Git is a transport and history authority, not a semantic merge engine.

See `docs/release.md` for the operational limits and the performance baseline.
