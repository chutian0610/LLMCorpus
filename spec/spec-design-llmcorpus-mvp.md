---
title: LLMCorpus Minimum Viable Product Specification
version: 1.0
date_created: 2026-12-14
last_updated: 2026-12-14
owner: LLMCorpus
tags: [design, architecture, data, process, mvp]
---

# Introduction

LLMCorpus MVP is a local-first personal corpus system that converts immutable evidence into auditable Markdown knowledge. This specification defines the minimum end-to-end product: manual Markdown ingestion, deterministic chunking, constrained local-model extraction, governed promotion, derived search and graph indexes, read-only question answering, and local daemon operations.

The specification is self-contained for implementers and AI agents. It establishes product requirements, data contracts, process rules, security boundaries, acceptance criteria, and test gates. It deliberately excludes formats and capabilities that were deferred from the MVP.

## 1. Purpose & Scope

### 1.1 Purpose

LLMCorpus MVP shall let one local user:

1. Add Markdown evidence by copying files into `raw-inbox/`.
2. Preserve immutable evidence lineage and stable identifiers.
3. Generate auditable Source Pages, Candidate Assertions, and Candidate Relationships using a local model.
4. Promote candidates into Wiki Pages only through validated Change Proposals.
5. Search, browse, graph, and answer questions without allowing the query path to mutate authoritative knowledge.

### 1.2 In Scope

This specification covers:

- The Git-authoritative repository layout.
- The local runtime, HTTP API, daemon task state, and command-line operations.
- Raw manifests, deterministic chunks, extraction records, Source Pages, Wiki Pages, Relationship Records, Dispute Pages, Area Pages, and Proposals.
- Manual Obsidian Markdown ingestion with hash deduplication.
- Local OpenAI-compatible extraction and Rust `graph-flow` query orchestration.
- SQLite WAL and SQLite FTS5 as derived indexes.
- An API-first web frontend and knowledge graph view, served from the packaged bundle.
- Git metadata sync and WebDAV synchronization for immutable Raw artifacts.

### 1.3 Out of Scope

The MVP shall not implement:

- PDF, EPUB, HTML, email, chat, image, audio, video, or code ingestion; PDF-to-Markdown conversion is a future asynchronous step.
- Vector retrieval, semantic reranking, GraphRAG, automatic semantic deduplication, and automatic consolidation.
- MCP as a runtime dependency or generic autonomous agent framework.
- Cloud model dispatch, multi-user accounts, LAN or public-network access.
- Offline mobile writes, rich-text Wiki editing, automatic Git semantic merges, automatic physical deletion.
- Postgres, Redis, Kafka, telemetry upload, or import of arbitrary historical note systems.
- WebDAV as a versioned database or the authority for Markdown/YAML knowledge records.

### 1.4 Intended Audience and Assumptions

The audience is the LLMCorpus implementation team and implementation-capable AI agents.

Assumptions:

- The user has a local Git repository and can configure a local WebDAV endpoint.
- The local model is exposed through an OpenAI-compatible endpoint on the same trust boundary.
- The user accepts that Markdown/YAML is authoritative and that indexes are rebuildable caches.
- Obsidian can read Markdown and YAML frontmatter but is not required for daemon operation.

## 2. Definitions

### 2.1 Core Evidence Terms

- **Raw**: An immutable captured input artifact. MVP Raw input is an Obsidian Markdown clipping.
- **Original Raw**: The first immutable captured artifact for an ingestion event.
- **Readable Raw**: The immutable Markdown representation used for reading, chunking, and citation. For MVP Markdown ingestion, it may refer to the same artifact identity as the Original Raw while remaining logically distinct.
- **Raw Manifest**: A Git-authoritative pointer record with stable identity, content hash, origin metadata, capture time, size, and lifecycle state.
- **Source**: The stable summary-level ingestion result for exactly one Original Raw.
- **Chunk**: A stable, addressable semantic segment of a Readable Raw.
- **Chunk Set**: An immutable segmentation run and manifest version.
- **Citation Anchor**: A structured pointer from a claim to a Chunk.

### 2.2 Knowledge Terms

- **Assertion**: A discrete, addressable claim in the knowledge layer. It must cite a Citation Anchor or be explicitly marked as a Hypothesis.
- **Candidate Assertion**: A model-extracted Assertion-like result stored with a Source until governed promotion.
- **Wiki Page**: A curated Markdown page that organizes related Assertions for one bounded topic.
- **Canonical Wiki Page**: The single page where an Assertion is authored; other pages reference rather than copy it.
- **Candidate Relationship**: A model-proposed typed edge requiring explicit promotion.
- **Relationship Record**: The Git-authoritative governance record for a semantic relationship.
- **Dispute**: A preserved conflict between Assertions.
- **Area**: A human-confirmed, evolving topical subdivision; it is classification, not storage or security boundary.

### 2.3 Change and Runtime Terms

- **Change Proposal**: A reviewable, atomic, validated proposed modification.
- **Human Edit Proposal**: A Change Proposal generated after detecting a valid direct Markdown edit.
- **Quarantine**: Holding state for invalid working-tree edits; authoritative files are restored to Git HEAD.
- **Extraction Record**: Auditable model-run metadata, candidate results, hashes, and status.
- **Derived Index**: SQLite data rebuilt from authoritative files and never treated as source of truth.
- **Governed Query Agent**: A bounded Rust `graph-flow` reasoning loop using authorized read-only tools.
- **Evidence Bundle**: The immutable, hash-addressable set of records supporting one answer.

## 3. Requirements, Constraints & Guidelines

### 3.1 Product Requirements

- **PRD-001**: The system shall operate as a single-user, local-first daemon with a loopback web UI.
- **PRD-002**: The system shall preserve evidence lineage from Answer to Assertion to Chunk to Readable Raw to Original Raw.
- **PRD-003**: The system shall prevent model output from directly changing authoritative Wiki state.
- **PRD-004**: The system shall support knowledge growth from hundreds to thousands of Markdown sources without changing repository structure.
- **PRD-005**: The system shall make every durable knowledge object addressable by a Stable ID.
- **PRD-006**: The system shall support local recovery when the derived index is deleted.
- **PRD-007**: The system shall support WebDAV synchronization of large immutable Raw artifacts while Git remains authoritative for text and metadata.

### 3.2 Functional Requirements

#### Repository and Initialization

- **REQ-001**: The initialized repository shall use the layout defined in [4.1](#41-repository-layout).
- **REQ-002**: `llmcorpus.toml` shall define schema version, runtime home, daemon identity, model endpoint, task limits, sensitivity policy, Git sync policy, WebDAV policy, and API bearer-token material.
- **REQ-003**: `init` shall create authoritative directories, `.gitignore`, configuration, runtime home, SQLite migrations, and schema-version records exactly once.
- **REQ-004**: `validate` shall detect missing required sections, malformed frontmatter, duplicate Stable IDs, invalid references, invalid enumerations, broken citation anchors, lifecycle conflicts, and schema-version mismatches.
- **REQ-005**: `rebuild-index` shall reconstruct SQLite, FTS, task projections, and graph projections from Git-authoritative files.
- **REQ-006**: `doctor` shall report configuration, schema, index freshness, task dead-letter state, Git state, WebDAV reachability, and model reachability.
- **REQ-007**: The daemon shall start in an unbound setup mode when no Knowledge Base is bound, shall serve only the setup API and the frontend in that mode, and shall record the bound repository path in its own daemon state directory so that the next launch resumes it.
- **REQ-008**: The setup API shall create or open a Knowledge Base by running the same initialization as `init`, shall validate the repository path before writing, and shall hand the effective API token to the browser session that performed the setup.
- **REQ-009**: The setup API shall exist only while the daemon is unbound, shall validate the `Host` header of every request and the `Origin` header of every state-changing request, and shall not disclose any token once the daemon is bound.

#### Daemon Modes

The daemon operates in exactly one of two modes.

| Mode | Entry condition | Served API | Knowledge Base |
| --- | --- | --- | --- |
| `unbound` | No binding pointer, no explicit path, or the bound path is unusable | Setup API and frontend only | None |
| `bound` | A binding pointer or explicit path resolves to an initialized Knowledge Base | The ordinary versioned API | Exactly one |

`llmcorpus` without a subcommand resolves the mode. An explicit `--path` wins, then the
binding pointer, then the daemon stays unbound. The setup API creates or opens a
Knowledge Base, the daemon binds it in process, and the page the user is looking at
becomes the ordinary application. `llmcorpus init` and `llmcorpus daemon --path` remain
available for scripts, CI, and remote starts, and share the initialization path with the
setup API.

#### Raw Ingestion

- **REQ-010**: MVP ingestion input shall be Markdown files manually copied into `raw-inbox/`.
- **REQ-011**: The daemon shall detect file stability by content-hash stability across two successive observations.
- **REQ-012**: The system shall calculate a SHA-256 content hash and globally deduplicate Original Raw by canonical content hash.
- **REQ-013**: A duplicate Raw shall be linked to the existing Source and shall not create a new Raw Manifest or Source Page.
- **REQ-014**: The Original Raw artifact shall be uploaded to WebDAV after capture; Git stores only its Raw Manifest and ingestion-state record.
- **REQ-015**: MVP Markdown clippings may record `original_raw_id` and `readable_raw_id` as distinct identifiers pointing to the same artifact content identity.
- **REQ-016**: Raw lifecycle shall be limited to `active`, `pinned`, and `archived`; Raw cannot be physically deleted by MVP operations.
- **REQ-017**: Archived Raw metadata remains available, while the original blob is omitted from default working-device synchronization.

#### Deterministic Chunks

- **REQ-020**: Chunking shall be deterministic Markdown structure segmentation and shall not invoke a model.
- **REQ-021**: Chunk Sets shall be immutable; rerunning segmentation creates a new `chunk_set_id` rather than mutating old Chunk IDs.
- **REQ-022**: Chunk records shall include stable Chunk ID, Chunk Set ID, Readable Raw ID, ordinal, heading path, source byte range, content hash, and text.
- **REQ-023**: Citation validation shall require the referenced Chunk ID, Chunk Set ID, and normalized content hash to match the current immutable Chunk Set.

#### Model Extraction

- **REQ-030**: Ingestion extraction shall call only a locally configured OpenAI-compatible endpoint.
- **REQ-031**: Deterministic preparation shall produce model input from validated Chunks; the model shall not choose chunk boundaries or generate Stable IDs.
- **REQ-032**: The model contract shall return JSON containing Source summary, key points, Candidate Assertions, Candidate Relationships, and Candidate Areas or Topics.
- **REQ-033**: The system shall schema-validate, hash, and store extraction output before creating Source Pages or candidates.
- **REQ-034**: Failed, malformed, schema-invalid, or invalid-citation extraction attempts shall enter bounded retry and then dead-letter state without mutating authoritative knowledge.
- **REQ-035**: Each extraction run shall store model name, prompt template identity, input Chunk IDs and hashes, output hash, usage, timestamps, error state, and attempt count in `extractions/`.
- **REQ-036**: Complete prompts and raw model responses shall remain in runtime home and shall not be committed to Git.

#### Source, Wiki, Area, and Relationship Pages

- **REQ-040**: Every Original Raw shall have at most one Source in a Knowledge Base.
- **REQ-041**: Source Pages shall use the fixed layout and required frontmatter defined in [4.5](#45-source-page).
- **REQ-042**: Wiki Pages shall use the fixed layout and required frontmatter defined in [4.6](#46-wiki-page).
- **REQ-043**: An Assertion shall be authored on exactly one Canonical Wiki Page and represented by an Obsidian-style block ID beginning with `^as_`.
- **REQ-044**: Other Wiki Pages may reference an Assertion but shall not copy its canonical text or block.
- **REQ-045**: Area Pages shall use identity-based paths and shall not require moving Source or Wiki files when classification changes.
- **REQ-046**: Relationship Records shall be authoritative for semantic relationships; Wikilinks are navigation or mention only.
- **REQ-047**: Wiki relationship types shall be limited to `supports`, `refines`, `supersedes`, `contradicts`, `depends_on`, and `related_to`.
- **REQ-048**: Source relationship types shall be limited to `duplicate_of`, `version_of`, `translation_of`, and `supersedes`.
- **REQ-049**: Disputes shall preserve conflicting Assertions and use the controlled resolution states and outcomes defined in [4.8](#48-relationship-dispute-and-area-contracts).

#### Proposals and Human Edits

- **REQ-060**: Candidate Assertions and Candidate Relationships shall enter authoritative knowledge only through Change Proposals.
- **REQ-061**: A Change Proposal shall contain immutable before/after snapshots or patches, affected Stable IDs, candidate lineage, evidence references, validation results, proposal reason, and lifecycle metadata.
- **REQ-062**: Proposal lifecycle shall be limited to `drafted`, `proposed`, `approved`, `rejected`, `applied`, `failed`, and `obsolete`.
- **REQ-063**: Approving a Proposal shall rerun hard validation, apply the atomic change, update derived indexes, and create exactly one Git commit.
- **REQ-064**: One Proposal shall promote at most one Candidate Assertion. Creating a new Canonical Wiki Page may occur in the same atomic Proposal as its first promoted Assertion.
- **REQ-065**: Rejecting a Proposal shall preserve the proposal and candidates without applying changes.
- **REQ-066**: A valid user Markdown edit shall be converted into a Human Edit Proposal before changing authoritative state.
- **REQ-067**: An invalid user Markdown edit shall enter Quarantine, preserve the user content separately for repair, restore the affected authoritative file to Git HEAD, and leave derived indexes unchanged.
- **REQ-068**: Automated ingestion commits may create Raw Manifests, Chunk Sets, Extraction Records, Source Pages, and candidates; they shall not apply Wiki Page promotions directly.

#### Search, Read, Graph, and Query

- **REQ-070**: MVP retrieval shall use SQLite FTS5 with lifecycle and sensitivity filters applied before result assembly.
- **REQ-071**: Search shall return Assertion hits grouped by Canonical Wiki Page and include stable IDs, titles, snippets, scores, lifecycle, sensitivity, and evidence anchors.
- **REQ-072**: Read views shall render Citation Anchors and support reverse navigation through Chunk to Readable Raw and Original Raw manifest.
- **REQ-073**: Graph queries shall expand depth one from the selected page by default and cap output at 300 nodes.
- **REQ-074**: Graph data shall be derived from governed records and indexes, not free Wikilinks alone.
- **REQ-075**: Normal question answering shall be read-only and shall not create or modify Wiki knowledge.
- **REQ-076**: The Query Agent shall use Rust `graph-flow` and only the internal read-only tools listed in [4.12](#412-query-agent-tools-and-policy).
- **REQ-077**: `web_fetch`, `read_local_file`, and `read_user_upload` shall remain registry metadata with MVP configuration value `disabled`; their execution is out of scope.
- **REQ-078**: Every answer shall include structured citations that resolve inside the immutable Evidence Bundle for the current query run.
- **REQ-079**: An answer with any invalid citation shall be rejected before delivery.
- **REQ-080**: If retrieved evidence is insufficient, the system shall return `insufficient_evidence=true` with the attempted retrieval summary and shall not invent an answer.
- **REQ-081**: Confirmed user feedback may create an immutable Interaction Raw and governed Feedback Extraction, producing only candidates or Hypotheses.
- **REQ-082**: New pages, corrections, merges, and splits resulting from feedback shall require explicit Change Proposals.

#### Tasks and Recovery

- **REQ-090**: Asynchronous work shall use a local daemon task queue backed by runtime state and recoverable from Git-authoritative state.
- **REQ-091**: Each task shall have a deterministic task key, idempotency scope, state, attempt count, next-run time, error, and related Stable ID.
- **REQ-092**: Retry policy shall use bounded exponential backoff and move exhausted tasks to `dead_letter`.
- **REQ-093**: Repeating a completed task by deterministic key shall not duplicate Raw, Source, Chunk Set, Extraction Record, Source Page, candidate, Proposal, or Git commit.
- **REQ-094**: Daemon startup shall acquire a single-instance file lock and refuse concurrent execution.
- **REQ-095**: A daemon killed during any stage shall resume safely after restart.
- **REQ-096**: Incompatible runtime schema versions shall prevent startup until migration or explicit recovery action succeeds.

### 3.3 Security Requirements

- **SEC-001**: HTTP and WebSocket APIs shall bind only to loopback in MVP.
- **SEC-002**: Every API request except unauthenticated health readiness shall require a bearer token configured in `llmcorpus.toml`.
- **SEC-003**: Content shall be labeled `sensitivity: local-only`, `private`, or `public`; absent or invalid sensitivity shall be treated as `local-only`.
- **SEC-004**: Model context assembly shall exclude content beyond the configured sensitivity policy before dispatch.
- **SEC-005**: MVP model dispatch shall be denied unless the endpoint is locally configured; no cloud endpoint may be enabled.
- **SEC-006**: Query Agent tools shall be capability-scoped, read-only, path-limited, result-size-limited, timeout-limited, and audited.
- **SEC-007**: API payloads and extracted model text shall never alter token material, configuration, tool grants, or authoritative files.
- **SEC-008**: Logs shall redact bearer tokens, credentials, and full sensitive model context.
- **SEC-009**: Tool grants and invocations shall be recorded with tool identity, scope, argument summary, result hash, duration, state, and query run identity.
- **SEC-010**: Direct authoritative writes by API clients, model output, or frontend operations are prohibited.

### 3.4 Constraints

- **CON-001**: Markdown and YAML under the authoritative directories are the only knowledge authority; SQLite is derived and rebuildable.
- **CON-002**: Git stores authoritative Markdown/YAML and manifests; WebDAV stores immutable Raw blobs; runtime home stores non-authoritative caches and secrets.
- **CON-003**: Stable IDs shall be typed ULIDs with prefixes listed in [4.3](#43-identifier-contract); they shall not be reused or renumbered.
- **CON-004**: Wiki Pages may be `draft`, `active`, `disputed`, `deprecated`, or `retired`; Assertions may be `candidate`, `hypothesis`, `active`, `disputed`, or `deprecated`; common durable objects may be `active`, `disputed`, `deprecated`, or `retired`; Areas may additionally be `candidate`.
- **CON-005**: MVP Git remote synchronization shall default to fetch/rebase-safe fast-forward every 15 minutes and shall never automatically push.
- **CON-006**: The release artifact shall be one installable directory that holds the Rust binary, the frontend bundle, and the embedded SQLite migrations.
- **CON-007**: MVP shall not support physical deletion of authoritative objects; retirement changes lifecycle and visibility only.
- **CON-008**: Runtime home shall remain outside Git and shall contain SQLite, blob cache, logs, credentials, model run artifacts, task state, locks, and quarantine blobs.
- **CON-009**: Rust workspace shall separate `crates/core` and `crates/server`; the frontend shall live under `frontend/`.
- **CON-010**: Server runtime shall use Tokio and Axum; frontend shall use TypeScript, Vite, React, TanStack Query, Cytoscape.js, and PWA packaging.

### 3.5 Guidelines

- **GUD-001**: Keep each Proposal small enough that a reviewer can understand its evidence and atomic effect.
- **GUD-002**: Prefer conservative extraction output over speculative assertions; unsupported model output should be marked as Hypothesis or rejected by validation.
- **GUD-003**: Avoid adding relationship types in MVP; extend vocabulary through a future specification and migration.
- **GUD-004**: Design repository schemas and APIs so later vector, PDF, MCP, and remote-access capabilities can be added without renumbering Stable IDs.
- **GUD-005**: Make all error messages reference object IDs, schema paths, and recovery commands where applicable.

## 4. Interfaces & Data Contracts

### 4.1 Repository Layout

```text
llmcorpus.toml
areas/
chunks/
disputes/
extractions/
proposals/
raw/
raw-inbox/
relationships/
sources/
wiki/
frontend/
crates/core/
crates/server/
```

`raw-inbox/` is ignored by Git. Runtime home is outside this tree. `frontend/` and Rust crates are product source, not user knowledge.

### 4.2 Configuration Contract

`llmcorpus.toml` shall support these logical groups:

```toml
schema_version = 1

[runtime]
home = "~/.local/state/llmcorpus/runtimes/knowledge-<path digest>"
daemon_id = "default"
api_bind = "127.0.0.1:7430"
bearer_token_env = "LLMCORPUS_TOKEN"

[model]
endpoint = "http://127.0.0.1:11434/v1"
api_key_env = "LLMCORPUS_MODEL_KEY"
ingestion_model = "local-model"
query_model = "local-model"
timeout_seconds = 120
max_output_tokens = 8192

[tasks]
stability_checks = 2
stability_interval_seconds = 2
max_attempts = 5
backoff_base_seconds = 2
backoff_max_seconds = 300

[sensitivity]
default = "local-only"
model_dispatch = ["public"]

[git_sync]
enabled = true
remote = "origin"
interval_seconds = 900
auto_push = false
strategy = "fast_forward"

[webdav]
enabled = true
endpoint = "https://example.example/dav/llmcorpus"
username_env = "LLMCORPUS_WEBDAV_USER"
password_env = "LLMCORPUS_WEBDAV_PASSWORD"
sync_original_raw = true

[query_agent]
framework = "graph-flow"
max_iterations = 8
tool_timeout_seconds = 10
evidence_bundle_max_records = 100

[tools.search]
enabled = true
[tools.read_page]
enabled = true
[tools.read_source]
enabled = true
[tools.read_assertion]
enabled = true
[tools.inspect_chunk]
enabled = true
[tools.expand_graph]
enabled = true
[tools.get_session_context]
enabled = true
[tools.web_fetch]
enabled = false
[tools.read_local_file]
enabled = false
[tools.read_user_upload]
enabled = false
```

Implementations may add fields but shall reject unknown schema versions. Secret values shall be read from environment variables, not stored in the Git file.

The runtime home of a new Knowledge Base is derived from its repository path, so two Knowledge Bases never share one SQLite index, one API token, and one device identity. The recorded path stays authoritative for an existing Knowledge Base.

### 4.3 Identifier Contract

Stable IDs use `<prefix><ULID>`. The `<ULID>` is 26 uppercase Crockford base-32 characters.

| Object | Prefix |
| --- | --- |
| Raw | `raw_` |
| Source | `src_` |
| Chunk | `chunk_` |
| Chunk Set | `chunkset_` |
| Assertion | `as_` |
| Relationship | `rel_` |
| Dispute | `dsp_` |
| Area | `area_` |
| Wiki Page | `page_` |
| Proposal | `proposal_` |
| Extraction | `extr_` |
| Candidate Assertion | `cad_` |
| Candidate Relationship | `crel_` |

Rules:

- IDs are globally unique within a Knowledge Base and permanent.
- IDs are never reused or renumbered.
- IDs may be serialized in file names, frontmatter, YAML records, Obsidian block IDs, APIs, and SQLite.
- A replacement or regenerated object receives a new ID and records lineage.

### 4.4 Raw Manifest and Ingestion State

Raw Manifest path: `raw/<raw_id>.yaml`

```yaml
api_version: 1
raw_id: raw_01EXAMPLEULID0000000000
kind: original
media_type: text/markdown
original_filename: example.md
content_sha256: 64 hexadecimal characters
size_bytes: 12345
captured_at: 2026-12-14T00:00:00Z
origin:
  type: obsidian_clip
  local_relative_path: raw-inbox/example.md
lifecycle:
  status: active
  archived_at: null
storage:
  backend: webdav
  key: raw/64 hexadecimal characters
  upload_state: uploaded
deduplication:
  canonical_sha256: 64 hexadecimal characters
  duplicate_of_raw_id: null
source_id: src_01EXAMPLEULID0000000000
```

Readable Raw Manifest fields shall include `raw_id`, `kind: readable`, `derived_from_raw_id`, conversion identity, and same content and storage conventions. For MVP Markdown input, conversion identity may record that Readable and Original content are byte-identical while IDs remain distinct.

Local ingestion state is runtime-only and shall use:

```text
detected -> hash_stable -> deduplicated -> manifest_committed -> webdav_uploaded -> chunks_committed -> extraction_requested -> extraction_succeeded
```

Failure states are `retrying`, `dead_letter`, and `quarantined`.

### 4.5 Source Page

Path: `sources/<source_id>.md`

Required frontmatter:

```yaml
---
source_id: src_01EXAMPLEULID0000000000
original_raw_id: raw_01EXAMPLEULID0000000000
readable_raw_id: raw_01EXAMPLEULID0000000000
chunk_set_id: chunkset_01EXAMPLEULID0000000000
extraction_id: extr_01EXAMPLEULID0000000000
title: Exact evidence title
language: en
primary_area: null
topics: []
sensitivity: local-only
status: active
created_at: 2026-12-14T00:00:00Z
updated_at: 2026-12-14T00:00:00Z
---
```

Required body sections, in order:

```markdown
## Summary

One bounded evidence summary.

## Key Points

- Short evidence-level point.

## Structure

| Chunk ID | Heading Path | Hash |
| --- | --- | --- |
| `chunk_...` | H1 > H2 | `sha256:...` |

## Candidate Assertions

| Candidate ID | Text | Evidence Chunk IDs | Confidence | Status |
| --- | --- | --- | --- | --- |
| `cad_...` | Claim text | `chunk_...` | 0.82 | proposed |

## Candidate Relationships

| Candidate Relationship ID | From | Relationship | To | Evidence | Status |
| --- | --- | --- | --- | --- | --- |
| `crel_...` | `page_...` | `refines` | `page_...` | `chunk_...` | proposed |

## Related Wiki Pages

- [[page_...|Page title]]
```

Required validation:

- `original_raw_id`, `readable_raw_id`, `chunk_set_id`, and `extraction_id` must resolve.
- Every Candidate Assertion evidence Chunk ID must resolve and pass hash validation.
- `sensitivity` and `status` must use controlled vocabularies.
- Source relationship records, if present, must resolve to Source IDs.

### 4.6 Wiki Page

Path: `wiki/<page_id>.md`

Required frontmatter:

```yaml
---
page_id: page_01EXAMPLEULID0000000000
title: Distributed Consensus
language: en
primary_area: null
topics: []
sensitivity: local-only
status: active
created_at: 2026-12-14T00:00:00Z
updated_at: 2026-12-14T00:00:00Z
---
```

Required body sections, in order:

```markdown
## Summary

Bounded page summary.

## Assertions

### Short assertion label

The assertion statement.

^as_01EXAMPLEULID0000000000

## Relationships

| Relationship ID | Direction | Type | Other Page | Status |
| --- | --- | --- | --- | --- |
| `rel_...` | outgoing | `refines` | [[page_...]] | active |

## Disputes

| Dispute ID | Status | Conflicting Assertions |
| --- | --- | --- |
| `dsp_...` | `open` | `^as_...`, `^as_...` |

## Sources

- [[src_...|Source title]]
```

Rules:

- Assertion block IDs are globally unique and immutable.
- Assertion content changes require a Human Edit Proposal or another governed Proposal.
- Canonical Assertion text is not copied into another page.
- Draft pages may exist but are excluded from normal search and model context.

### 4.7 Extraction Contract

Path: `extractions/<source_id>/<extraction_id>.yaml`

Required logical shape:

```yaml
api_version: 1
extraction_id: extr_01EXAMPLEULID0000000000
source_id: src_01EXAMPLEULID0000000000
chunk_set_id: chunkset_01EXAMPLEULID0000000000
status: succeeded
model:
  provider: local_openai_compatible
  endpoint_profile: local
  name: local-model
  prompt_template_id: markdown-extraction-v1
  request_json_sha256: sha256:...
  response_json_sha256: sha256:...
input:
  chunk_ids: []
  chunk_hashes: []
output:
  source_summary: Bounded summary
  key_points: []
  candidate_assertions:
    - candidate_id: cad_01EXAMPLEULID0000000000
      text: Exact claim
      evidence_chunk_ids: []
      confidence: 0.82
      is_hypothesis: false
  candidate_relationships:
    - candidate_relationship_id: crel_01EXAMPLEULID0000000000
      from_page_hint: Topic title
      relationship_type: related_to
      to_page_hint: Topic title
      evidence_chunk_ids: []
      confidence: 0.61
  candidate_areas:
    - area_hint: Distributed systems
      confidence: 0.70
  candidate_topics: []
attempt:
  count: 1
  last_attempt_at: 2026-12-14T00:00:00Z
  error: null
created_at: 2026-12-14T00:00:00Z
updated_at: 2026-12-14T00:00:00Z
```

The runtime may retain complete prompt and raw response separately. Extraction YAML contains hashes and normalized validated output, not credentials or full raw model transcripts.

### 4.8 Relationship, Dispute, and Area Contracts

Relationship Record path: `relationships/<relationship_id>.yaml`

```yaml
api_version: 1
relationship_id: rel_01EXAMPLEULID0000000000
kind: wiki
from_id: page_01EXAMPLEULID0000000000
to_id: page_01EXAMPLEULID0000000000
relationship_type: refines
status: active
evidence_assertion_ids: []
evidence_chunk_ids: []
created_from_candidate_relationship_id: crel_01EXAMPLEULID0000000000
created_at: 2026-12-14T00:00:00Z
updated_at: 2026-12-14T00:00:00Z
```

Source relationships use `kind: source`, Source IDs, and the Source relationship vocabulary.

Dispute Page path: `disputes/<dispute_id>.md`.

Required dispute status values: `open`, `resolving`, `resolved`, `obsolete`.

Required resolution outcomes: `resolved_for`, `resolved_against`, `resolved_synthesis`, `resolved_temporal`, `resolved_obsolete`.

Dispute frontmatter shall identify conflicting Assertion IDs, status, outcome, evidence, temporal scope when applicable, and timestamps. The body shall explain the conflict and resolution without deleting either historical Assertion.

Area Page path: `areas/<area_id>.md`.

Required Area frontmatter includes `area_id`, `title`, `aliases`, `status`, `inclusion_criteria`, `created_at`, and `updated_at`. Candidate Areas are advisory until promoted by Proposal. Area assignment is metadata; it never moves Source or Wiki files.

### 4.9 Change Proposal Contract

Proposal path: `proposals/<proposal_id>.md`

Required frontmatter:

```yaml
---
proposal_id: proposal_01EXAMPLEULID0000000000
title: Promote candidate assertion
kind: candidate_assertion_promotion
status: proposed
created_from: extraction
extraction_id: extr_01EXAMPLEULID0000000000
candidate_id: cad_01EXAMPLEULID0000000000
affected_ids:
  - page_01EXAMPLEULID0000000000
  - as_01EXAMPLEULID0000000000
evidence_chunk_ids:
  - chunk_01EXAMPLEULID0000000000
sensitivity: local-only
created_at: 2026-12-14T00:00:00Z
updated_at: 2026-12-14T00:00:00Z
---
```

Proposal kinds in MVP:

| Kind | Effect |
| --- | --- |
| `candidate_assertion_promotion` | Create or update one Canonical Wiki Page and promote one Candidate Assertion to one Assertion |
| `candidate_relationship_promotion` | Create one Relationship Record from one Candidate Relationship |
| `candidate_area_promotion` | Create or confirm one Area Page |
| `human_edit` | Apply one validated direct user Markdown edit |
| `feedback_candidate` | Apply one governed feedback candidate |
| `lifecycle_change` | Change controlled lifecycle state without physical deletion |

Required body sections:

```markdown
## Reason

Why this change is proposed.

## Evidence

Structured Chunk and Source references.

## Before

Relevant authoritative state snapshot or patch.

## After

Proposed authoritative state snapshot or patch.

## Validation

Validation profile, timestamp, result, and error list.

## Application

Approval actor, application result, Git commit, and index update result.
```

Before and After snapshots shall be self-contained enough to replay or reject the change after unrelated local edits. Application is rejected if revalidation changes the evidence set, invalidates citations, creates duplicate IDs, violates schema, or finds a moved Git HEAD that makes the patch ambiguous.

### 4.10 Derived Index Contract

SQLite is runtime-only and shall store:

| Projection | Minimum content |
| --- | --- |
| `objects` | Stable ID, type, file path, title, status, sensitivity, updated timestamp, content hash |
| `chunks` | Chunk ID, Chunk Set ID, Raw IDs, ordinal, heading path, byte offsets, hash, normalized text |
| `search` | FTS5 index over Source, Wiki, Assertion, Dispute, and Area text with Stable IDs and sensitivity/lifecycle columns |
| `relationships` | Relationship ID, kind, direction, endpoints, type, status, evidence IDs |
| `candidates` | Candidate ID, kind, Source ID, extraction ID, status, proposal ID, confidence |
| `proposals` | Proposal ID, kind, status, affected IDs, validation hash, application commit |
| `graph` | Governed page and source nodes/edges with status and sensitivity |
| `task_projection` | Recoverable task keys, states, attempts, related IDs, and next-run metadata |
| `schema_metadata` | Application schema version, migration version, index generation, last rebuild |

Rules:

- SQLite runs in WAL mode.
- Deleting SQLite is safe and recoverable with `rebuild-index`.
- Index writes occur only after authoritative capture succeeds or as part of Proposal application.
- If index and Git state diverge, Git wins and `doctor` shall mark the index stale.

### 4.11 HTTP API Contract

All routes except `GET /healthz` require `Authorization: Bearer <token>`. The server binds loopback only.

Common response envelope:

```json
{
  "data": {},
  "error": null
}
```

Error envelope:

```json
{
  "data": null,
  "error": {
    "code": "VALIDATION_FAILED",
    "message": "Citation chunk hash mismatch",
    "details": [{"path": "$.candidate_assertions[0]", "reason": "hash_mismatch"}]
  }
}
```

MVP endpoints:

| Method | Path | Purpose |
| --- | --- | --- |
| `GET` | `/healthz` | Unauthenticated process readiness |
| `GET` | `/api/v1/status` | Repository, schema, index, task, Git, WebDAV, and model status |
| `POST` | `/api/v1/validate` | Validate working tree or a Proposal |
| `POST` | `/api/v1/index/rebuild` | Rebuild derived indexes |
| `GET` | `/api/v1/objects/{id}` | Read an object projection with citation-aware fields |
| `GET` | `/api/v1/search` | Execute lifecycle- and sensitivity-filtered FTS query |
| `GET` | `/api/v1/pages/{page_id}` | Read canonical Wiki Page projection |
| `GET` | `/api/v1/sources/{source_id}` | Read Source Page projection |
| `GET` | `/api/v1/assertions/{assertion_id}` | Read Assertion and evidence links |
| `GET` | `/api/v1/chunks/{chunk_id}` | Inspect Chunk and lineage |
| `GET` | `/api/v1/graph` | Expand governed graph from page or area |
| `GET` | `/api/v1/candidate-relationships` | List Candidate Relationships with direction, endpoints, evidence, status, and Source lineage |
| `GET` | `/api/v1/relationships` | List the governed Relationship Records |
| `GET` | `/api/v1/proposals` | List Proposals by status and kind |
| `GET` | `/api/v1/proposals/{proposal_id}` | Read Proposal and validation result |
| `POST` | `/api/v1/proposals/{proposal_id}/approve` | Revalidate and atomically apply |
| `POST` | `/api/v1/proposals/{proposal_id}/reject` | Preserve rejection |
| `POST` | `/api/v1/query` | Start a bounded query run |
| `GET` | `/api/v1/query/runs/{run_id}` | Read run state and answer |
| `POST` | `/api/v1/query/runs/{run_id}/feedback` | Confirm and capture governed feedback |

`POST /api/v1/query` request:

```json
{
  "query": "What changes after Raft introduced leader election?",
  "session_id": null,
  "filters": {
    "max_sensitivity": "public",
    "statuses": ["active"]
  },
  "limits": {
    "search_results": 20,
    "max_tool_calls": 16,
    "max_output_tokens": 2048
  }
}
```

`GET /api/v1/query/runs/{run_id}` response:

```json
{
  "data": {
    "run_id": "query-run-uuid",
    "state": "answered",
    "answer_markdown": "Supported answer.",
    "insufficient_evidence": false,
    "citations": [
      {
        "citation_id": 1,
        "assertion_id": "as_...",
        "chunk_id": "chunk_...",
        "chunk_set_id": "chunkset_...",
        "chunk_sha256": "sha256:...",
        "source_id": "src_...",
        "original_raw_id": "raw_..."
      }
    ],
    "evidence_bundle_sha256": "sha256:...",
    "tool_invocations": [],
    "token_usage": {"input": 1200, "output": 320},
    "created_at": "2026-12-14T00:00:00Z"
  },
  "error": null
}
```

Graph response nodes shall include Stable ID, kind, title, status, and sensitivity; edges shall include governed Relationship ID, type, direction, and status. The response shall indicate whether the 300-node cap was reached.

### 4.12 Query Agent Tools and Policy

| Tool | Purpose | MVP State |
| --- | --- | --- |
| `search` | Filtered FTS candidate discovery | enabled |
| `read_page` | Read a bounded Wiki Page projection | enabled |
| `read_source` | Read a Source summary and evidence structure | enabled |
| `read_assertion` | Read canonical Assertion and citations | enabled |
| `inspect_chunk` | Validate and inspect one Chunk | enabled |
| `expand_graph` | Expand governed depth-one relationships | enabled |
| `get_session_context` | Read bounded prior turns and Evidence Bundle metadata | enabled |
| `web_fetch` | Future externally scoped fetch | disabled metadata only |
| `read_local_file` | Future explicitly granted local file read | disabled metadata only |
| `read_user_upload` | Future explicitly granted upload read | disabled metadata only |

Governed loop rules:

- The initial planner shall use search and session context before page reads.
- Tool calls are bounded by configured iteration, timeout, and result-size limits.
- Every result is added to a run-scoped Evidence Bundle with input/output hashes.
- The agent cannot invoke unregistered tools or alter grants at runtime.
- The finalizer cannot return citations outside the Evidence Bundle.
- The answer path contains no authoritative mutation tools.

### 4.13 CLI Contract

One release binary exposes:

```text
llmcorpus [--path <repository>]
llmcorpus init [--path <repository>]
llmcorpus daemon [--path <repository>]
llmcorpus validate [--path <repository>] [--strict]
llmcorpus rebuild-index [--path <repository>]
llmcorpus doctor [--path <repository>] [--json]
llmcorpus status [--path <repository>] [--json] [--watch]
```

`llmcorpus` without a subcommand launches the daemon in the mode resolved from the
binding pointer and the optional `--path`, as defined in [3.2](#32-functional-requirements).
It is the single command a first-time user needs.

Exit codes:

| Code | Meaning |
| --- | --- |
| `0` | Success |
| `2` | Invalid arguments or configuration |
| `3` | Validation failed |
| `4` | Schema or migration incompatibility |
| `5` | Lock, permission, or single-instance failure |
| `6` | External dependency unavailable |
| `7` | Task dead-letter present in strict mode |

### 4.14 Web Frontend Contract

The PWA shall provide MVP views for:

1. Guided setup when the daemon is unbound: repository path, Git work tree state, local
   model endpoint, and the result of the initialization.
2. Status and diagnostics.
3. Search and grouped result navigation.
4. Wiki, Source, Assertion, Chunk, Dispute, Area, and Proposal read views.
5. Proposal approve/reject with validation errors and diffs.
6. Query answer and structured citation navigation.
7. Governed feedback capture.
8. Knowledge graph centered on one page with depth-one expansion.

The frontend shall not write authoritative files except by invoking Proposal API operations. It shall respect disabled tools and sensitivity-filtered API responses.

The frontend shall keep the API token in local storage after the setup handshake so that a
reload does not require the user to paste it again, and shall offer token entry only when
no stored token is accepted.

## 5. Acceptance Criteria

### Ingestion and Deduplication

- **AC-001**: Given `raw-inbox/example.md` is stable, When daemon captures it, Then a deduplicated Raw, Raw Manifest, Source, Chunk Set, Extraction Record, and Source Page exist; Git contains authoritative metadata and the Raw blob upload is scheduled or completed.
- **AC-002**: Given the same Markdown content is copied again under another filename, When stability checks complete, Then no new Raw Manifest or Source is created and the task links the filename event to the existing Source.
- **AC-003**: Given an unstable or unreadable file, When ingestion runs, Then no partial authoritative object is committed and the task remains retrying until its bounded policy is exhausted.

### Recovery and Integrity

- **AC-010**: Given Git-authoritative files and the runtime SQLite file exists, When `rebuild-index` runs, Then the derived index is replaced and Git work-tree content is unchanged.
- **AC-011**: Given SQLite is deleted, When `llmcorpus rebuild-index` runs, Then search, graph, task projection, and object lookup succeed from authoritative files.
- **AC-012**: Given a daemon is killed after manifest commit but before chunking, When it restarts, Then it resumes from durable task state and creates each authoritative object exactly once.
- **AC-013**: Given an incompatible schema version, When daemon starts, Then startup fails with exit code `4` and does not mutate authority or indexes.

### Extraction and Promotion

- **AC-020**: Given a model returns invalid JSON or an invalid Chunk citation, When extraction validation runs, Then no Source Page candidate is published as valid and the task retries or enters `dead_letter`.
- **AC-021**: Given a valid Candidate Assertion with a resolvable Chunk citation, When the user approves its Proposal, Then exactly one Candidate Assertion becomes exactly one Assertion on its Canonical Wiki Page and exactly one Git commit is created.
- **AC-022**: Given approval is requested after evidence was modified, When hard revalidation runs, Then the Proposal application is rejected when Chunk ID, Chunk Set ID, or hash no longer validates.
- **AC-023**: Given a candidate requires a new Wiki Page, When its Proposal is approved, Then the first page version and first Assertion are applied in one atomic Git commit.

### Human Edits

- **AC-030**: Given a valid direct Markdown edit, When the watcher processes the change, Then a Human Edit Proposal is created and Git HEAD and derived indexes do not accept the raw working-tree change before approval.
- **AC-031**: Given an invalid direct Markdown edit, When validation runs, Then user content enters Quarantine, the authoritative file is restored from Git HEAD, indexes remain unchanged, and the diagnostic names the violated rule.

### Search, Graph, and Query

- **AC-040**: Given 100 Markdown Sources, When the user runs representative local FTS queries, Then P95 API latency is below 2 seconds on the development baseline.
- **AC-041**: Given content is `local-only` and request sensitivity is `public`, When search or model context is assembled, Then the content is excluded from results and context.
- **AC-042**: Given a Wiki Page has governed relationships, When graph expansion runs, Then only governed edges are returned, at depth one by default, with no more than 300 nodes.
- **AC-043**: Given a query has sufficient evidence, When the Query Agent finishes, Then every returned citation resolves inside the Evidence Bundle and Chunk lineage reaches the Original Raw manifest.
- **AC-044**: Given an answer contains a citation that fails validation, When delivery is attempted, Then the answer is rejected and the run reports a citation validation error rather than returning the answer.
- **AC-045**: Given retrieved evidence is insufficient, When the Query Agent finalizes, Then the response returns `insufficient_evidence=true` and does not provide an unsupported factual answer.
- **AC-046**: Given normal question answering, When any tool completes, Then no authoritative file changes and all calls are recorded in Tool Invocation Records.

### Feedback and Security

- **AC-050**: Given the user confirms feedback on an answer, When feedback capture runs, Then one immutable Interaction Raw and governed Feedback Extraction are created before any candidate or Hypothesis becomes visible.
- **AC-051**: Given feedback suggests a new claim or page, When extraction completes, Then it remains a candidate or Hypothesis until an explicit Proposal is approved.
- **AC-052**: Given an API request lacks a bearer token, When it reaches any authenticated route, Then the server returns unauthorized and performs no repository operation.
- **AC-053**: Given an external request targets the non-loopback interface, When daemon listens, Then the connection is unavailable by configuration and runtime binding.

### Sync and Lifecycle

- **AC-060**: Given Git remote sync is enabled, When 15 minutes elapse, Then the daemon fetches and fast-forwards only; it does not push.
- **AC-061**: Given Git and WebDAV both contain state, When synchronizing, Then Markdown/YAML remains authoritative and WebDAV is used only for immutable Raw artifact transfer.
- **AC-062**: Given a Raw is archived, When a new device performs default sync, Then its Source and Wiki knowledge remain available while the archived original blob is omitted.
- **AC-063**: Given a user retires a Wiki Page, When the lifecycle Proposal applies, Then the page remains in Git with `status: retired`, disappears from default search and model context, and is not deleted.

## 6. Test Automation Strategy

### Test Levels

- **Unit**: ID generation/parsing, frontmatter/YAML parsing, deterministic Markdown chunking, lifecycle transitions, sensitivity filtering, Proposal patch application, citation validation, and task backoff.
- **Contract**: Configuration schema, Raw Manifest, Source Page, Wiki Page, extraction output, Relationship Record, Dispute, Proposal, SQLite projection, HTTP API, and CLI output.
- **Integration**: Ingestion, deduplication, WebDAV upload, model retry/dead-letter, Proposal application commit, Human Edit quarantine, index rebuild, and daemon restart recovery.
- **End-to-End**: Copy fixture Markdown, run daemon, promote a candidate, search, graph-expand, ask a question, validate citations, submit feedback, kill/restart daemon, and delete/rebuild SQLite.
- **Property/Fuzz**: Malformed Markdown/YAML, duplicate IDs, cyclic graph references, oversized files, truncated model JSON, invalid UTF-8, path traversal, token-free API requests, and conflicting edits.
- **Performance**: 100-source fixture search and graph API benchmarks; report P50, P95, and P99.

### Frameworks and Tooling

- Rust unit/integration tests use the built-in test runner.
- HTTP contract tests exercise Axum handlers through an in-process server.
- SQLite migrations and FTS behavior are tested with temporary runtime homes.
- Git operations use temporary bare upstream and work-tree repositories.
- WebDAV tests use an injectable client and a local test server.
- Model tests use an OpenAI-compatible fake endpoint and deterministic fixture responses.
- Frontend uses component tests for citation, Proposal diff, query answer, graph cap, and error views; Playwright covers the local end-to-end path.

### Test Data and Isolation

- Every test creates a temporary repository, runtime home, Git identity, and port-free loopback server.
- Fixtures use Stable IDs generated per test or explicitly fixed per table; tests never depend on production repositories.
- Model tests inject scripted responses; production tests never call a real model.
- Git tests reset to temporary remotes; WebDAV tests clean object prefixes.

### CI Gates and Coverage

Required CI commands:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd frontend && pnpm install --frozen-lockfile && pnpm typecheck && pnpm test && pnpm build
```

Release gate additionally runs API, CLI, migration, recovery, and performance tests and produces the installable release artifact with the frontend bundle. Coverage targets are 80% line coverage for `crates/core`, 70% for `crates/server`, and critical-path coverage rather than a global frontend percentage.

## 7. Rationale & Context

Markdown/YAML authority preserves user ownership, Obsidian compatibility, human review, and long-term recoverability. SQLite exists for query performance and transactions but must never become a second source of truth. Git supplies version audit and atomic commits for metadata and knowledge; WebDAV solves large immutable blob transfer without making an object store authoritative.

Raw-first ingestion and hash deduplication prevent repeated evidence from multiplying Sources. One Source per Original Raw gives stable navigation and avoids source identity drift. Deterministic chunking makes citations stable and testable; model-proposed chunking would undermine provenance.

Proposals separate candidate generation from belief formation. Local model extraction lowers privacy risk, while hard schema and citation checks limit hallucination before it enters the knowledge graph. One-candidate-per-Proposal keeps approval, diff review, rollback, and failure diagnosis tractable.

Governed read-only question answering keeps Q&A from silently rewriting memory. Feedback becomes evidence only after confirmation and extraction, preserving the distinction between conversation and curated knowledge. `graph-flow` supplies local Rust orchestration without introducing Python sidecars or a general autonomous agent platform.

Deferred capabilities reduce MVP risk. Vector retrieval, PDF conversion, MCP, cloud models, LAN access, automatic merging, and physical deletion each expand security, recovery, or data-model complexity before the core evidence and proposal loop is proven.

## 8. Dependencies & External Integrations

### External Systems

- **EXT-001**: Git repository and optional remote — authoritative text history, atomic Proposal commits, and fast-forward synchronization.
- **EXT-002**: WebDAV server — storage and transfer of immutable Original Raw blobs and future derived artifact archives.
- **EXT-003**: Local OpenAI-compatible model server — bounded ingestion extraction and query answer generation.

### Third-Party Services

- **SVC-001**: Local model endpoint — OpenAI-compatible chat completion, bounded response size, and local network trust boundary.
- **SVC-002**: WebDAV service — authenticated upload, download, existence check, and archive marker support.

### Infrastructure Dependencies

- **INF-001**: Local filesystem — Git work tree, stable file watching, atomic rename support, and runtime home.
- **INF-002**: SQLite with WAL and FTS5 — local derived relational, transactional, and full-text indexes.
- **INF-003**: Loopback TCP — API and frontend transport.

### Data Dependencies

- **DAT-001**: Obsidian Markdown clippings — UTF-8 Markdown with optional YAML frontmatter, copied manually into `raw-inbox/`.
- **DAT-002**: Prompt template package — versioned prompt identity, schema, and normalization rules.
- **DAT-003**: SQLite migrations — ordered, versioned, and embedded in the release binary.

### Technology Platform Dependencies

- **PLT-001**: Rust stable toolchain and Tokio runtime for core and daemon execution.
- **PLT-002**: Axum HTTP runtime for API and static assets.
- **PLT-003**: Rust `graph-flow` for stateful Query Agent orchestration, conditional edges, bounded loops, and resume-safe session state.
- **PLT-004**: TypeScript, Vite, React, TanStack Query, Cytoscape.js, and PWA toolchain for the frontend.

### Compliance Dependencies

- **COM-001**: Local privacy policy — sensitive content must remain under the configured local trust boundary.
- **COM-002**: Audit policy — durable object creation, approval, application, tool invocation, and lifecycle change must remain attributable.

## 9. Examples & Edge Cases

### Happy-Path Ingestion

```text
1. User copies example.md to raw-inbox/.
2. Daemon observes the same SHA-256 twice.
3. It computes raw_01..., detects no duplicate, commits a Raw Manifest.
4. It uploads the artifact to WebDAV.
5. It creates readable raw identity raw_02..., a Chunk Set, and deterministic Chunks.
6. It sends only policy-allowed text and metadata to the local model.
7. It validates extraction JSON and citations.
8. It commits extr_01..., src_01..., cad_01..., crel_01..., and the Source Page.
9. The UI shows the Source and pending candidates.
```

### Candidate Promotion

```text
Given:
  cad_01 claims "Protocol X uses lease renewal."
  chunk_03 has chunk_set_01 and content_sha256 ABC...

When:
  The user approves proposal_01.

Then:
  Revalidation confirms chunk_03/chunk_set_01/ABC...
  page_01 gains one ^as_01 block.
  cad_01 is marked promoted and linked to as_01.
  proposal_01 becomes applied with the Git commit.
  SQLite and graph projections update from the new authoritative state.
```

### Invalid Human Edit

```text
Given wiki/page_01.md is valid at Git HEAD.
When the user removes a required section and duplicates an Assertion block ID.
Then validation records both errors.
The edited bytes are copied to runtime Quarantine.
Git checkout restores wiki/page_01.md.
Indexes continue to describe Git HEAD.
The UI links the Quarantine artifact to repair guidance.
```

### Insufficient Evidence

```text
Query: "Compare framework A release policy with framework B."
Search finds only a Source mentioning framework A.
The agent cannot retrieve any governed claim about framework B.
Final response:
  insufficient_evidence = true
  attempted searches and read tools are summarized
  no unsupported comparison sentence is returned.
```

### Archived Raw

```text
raw_01 is archived after Source src_01 and Wiki knowledge remain active.
Git still contains raw/raw_01.yaml.
WebDAV retains the immutable blob.
A new machine's default sync downloads manifests and knowledge but not the archived original artifact.
Search, Assertion reading, and stored metadata continue to work.
Explicit restore is required before inspecting the original bytes locally.
```

### Edge Cases

| Case | Required behavior |
| --- | --- |
| Same file copied twice | Same canonical hash deduplicates to the existing Source |
| Same text with different Markdown metadata | Canonical content policy decides identity; implementations shall document the normalized hash policy and never silently create a second Source for identical canonical content |
| Model returns plausible but unanchored claim | Store as failed extraction or unsupported result; do not promote |
| Chunk rerun changes segmentation | Preserve old Chunk Set and create a new Chunk Set with lineage |
| Git remote moved forward | Fetch; only fast-forward; otherwise leave local change conflict to human resolution |
| WebDAV unavailable | Authority remains locally usable; upload retries and eventually dead-letters |
| Model endpoint unavailable | Chunks and manifest may commit; extraction waits or retries without creating fake output |
| Query includes only `draft` evidence | Default filters exclude it; explicit allowed-status filtering is required |
| Graph has cycles | Depth and node caps terminate traversal |
| Two daemon processes start | The second exits with lock failure |

## 10. Validation Criteria

### Structural Validation

1. All required directories exist and ignore rules match this specification.
2. Configuration parses, has schema version `1`, and contains no literal secrets.
3. All Stable IDs match their prefix and ULID grammar.
4. All required frontmatter fields, controlled enums, timestamps, and body sections are present.
5. Every referenced Raw, Source, Chunk, Assertion, Page, Area, Proposal, Extraction, Relationship, Candidate, or Dispute resolves.

### Semantic Validation

1. No Original Raw has multiple Sources.
2. No Assertion has multiple Canonical Wiki Pages.
3. Every active Assertion has at least one valid Citation Anchor or explicit Hypothesis status.
4. Every model candidate links to an Extraction Record and Source.
5. Every governed relationship uses the allowed type vocabulary and points to objects of the required kind.
6. Every dispute names existing, distinct conflicting Assertions and a valid lifecycle/resolution combination.
7. Area assignment never requires or produces file movement.

### Process Validation

1. Ingestion task replay is idempotent for each deterministic task key.
2. Proposal application produces one Git commit and updates Proposal state atomically with respect to its validation record.
3. Human edit handling either creates a Proposal or quarantines and restores Git HEAD.
4. Index rebuild can run while the daemon is stopped and yields a deterministic schema/content-compatible projection.
5. Killing and restarting at each ingestion and Proposal stage leaves no duplicate authority.

### Security Validation

1. API rejects missing, malformed, or incorrect bearer tokens.
2. Runtime binding is loopback only.
3. `local-only` and exceeding-sensitivity content never reaches model context.
4. Disabled tools return policy errors and produce no fetches or file reads.
5. Query answers cannot cite outside their Evidence Bundle.
6. Logs and API errors do not expose secrets or unrestricted raw sensitive context.

### Release Validation

1. `cargo fmt`, `cargo clippy`, `cargo test`, frontend typecheck, frontend tests, and frontend build pass.
2. The packaged release artifact serves the frontend bundle from disk, and the executable carries no copy of it.
3. Fresh `init`, empty repository `status`, fixture ingestion, promotion, search, graph, query, feedback, restart, and SQLite rebuild pass.
4. The unbound daemon serves the setup API, the setup API creates and binds a Knowledge
   Base, the bound daemon resumes that Knowledge Base from the binding pointer, and a
   setup request with a foreign `Host` or `Origin` header is refused.
5. Schema-version mismatch, duplicate daemon, invalid token, WebDAV failure, and model failure tests pass.
6. Performance benchmark meets the 100-source P95 target and records machine baseline.

## 11. Related Specifications / Further Reading

- `GLOSSARY.md`
- `docs/adr/0001-markdown-authoritative-with-derived-local-index.md`
- `docs/adr/0002-git-metadata-with-webdav-immutable-blobs.md`
- `docs/adr/0003-raw-first-asynchronous-ingestion.md`
- `docs/adr/0004-raw-manifests-with-local-ingestion-state-machine.md`
- `docs/adr/0005-obsidian-native-assertion-blocks.md`
- `docs/adr/0006-two-layer-raw-with-one-source-per-original.md`
- `docs/adr/0007-unified-change-proposals-and-human-edits.md`
- `docs/adr/0008-typed-ulids-for-knowledge-objects.md`
- `docs/adr/0009-git-authoritative-chunk-manifests-and-source-pages.md`
- `docs/adr/0010-context-isolation-before-model-dispatch.md`
- `docs/adr/0011-no-automatic-semantic-git-merges.md`
- `docs/adr/0012-idempotent-retries-with-dead-letter-queue.md`
- `docs/adr/0013-grow-areas-with-storage-independent-identities.md`
- `docs/adr/0014-stable-page-layouts-for-areas-sources-and-wikis.md`
- `docs/adr/0015-assertion-lifecycle-disputes-and-controlled-relationships.md`
- `docs/adr/0016-immutable-conversions-chunk-sets-and-citation-validation.md`
- `docs/adr/0017-deterministic-retrieval-deduplication-and-consolidation.md`
- `docs/adr/0018-api-first-clients-with-embedded-pwa.md`
- `docs/adr/0019-rust-monorepo-local-runtime-and-config-boundary.md`
- `docs/adr/0020-local-model-ingestion-contract.md`
- `docs/adr/0021-extraction-records-and-candidate-assertion-lifecycle.md`
- `docs/adr/0022-automated-ingestion-commits-and-proposal-application.md`
- `docs/adr/0023-search-contract-and-citation-aware-read-views.md`
- `docs/adr/0024-operation-initialization-release-and-test-baseline.md`
- `docs/adr/0025-relationship-records-dispute-resolution-and-retirement.md`
- `docs/adr/0026-candidate-promotion-human-edits-and-default-sync.md`
- `docs/adr/0027-object-lifecycles-and-candidate-relationships.md`
- `docs/adr/0028-read-only-qa-with-governed-feedback-extraction.md`
- `docs/adr/0029-governed-query-agent-with-capability-scoped-tools.md`
- `docs/adr/0030-governed-candidate-promotion-and-atomic-application.md`
- `docs/adr/0031-search-index-and-citation-aware-read-views.md`
- `docs/adr/0032-govern-direct-markdown-edits-with-proposals-and-quarantine.md`
- `docs/adr/0033-governed-relationship-records-and-bounded-graph.md`
- `docs/adr/0034-local-device-identity-scopes-raw-restore.md`
- `docs/adr/0035-guided-first-run-setup-in-the-embedded-web-ui.md`
- `docs/adr/0036-serve-the-frontend-bundle-from-disk-instead-of-embedding-it.md`
