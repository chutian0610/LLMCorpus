# Assertion dispute resolution design

## Intent

Let a human preserve and resolve disagreements between canonical Assertions without deleting either side or rewriting their evidence. Dispute creation and every lifecycle/result change are reviewed atomic proposals. Resolution outcomes change only controlled dispute and Assertion state; historical content remains readable.

## Goals

- Store a Dispute as Git-authoritative Markdown at `disputes/<dispute_id>.md` with Stable ID `disp_`.
- Record exactly two conflicting canonical Assertion IDs, dispute-specific Chunk citations, temporal scope, status, timestamps, resolution, selected Assertion where applicable, and lifecycle history.
- Support the ADR-controlled statuses `open`, `resolving`, `resolved`, and `obsolete`.
- Support the controlled outcomes `resolved_for`, `resolved_against`, `resolved_synthesis`, `resolved_temporal`, and `resolved_obsolete`.
- Show disputes, sides, evidence, temporal scope, resolution state, and related Assertions in API and UI.
- Mark both affected Assertions `disputed` when a dispute is applied.
- Apply every dispute creation, lifecycle transition, and resolution through the existing validated ProposalService.
- Preserve both original Assertions, their Stable IDs, source lineage, citations, and content after resolution.

## Non-goals

- No automatic conflict detection, automatic resolution, or model-authored resolution.
- No semantic Git merge or external synchronization behavior.
- No deletion of Assertion blocks or Dispute Pages.
- No free-form status or outcome values outside the controlled vocabularies.

## Constraints

- ADR-0015 and ADR-0025 define Dispute Page location, statuses, outcomes, and proposal-governed resolution.
- ADR-0026 says the PWA creates Dispute Proposals rather than directly changing authority.
- ADR-0030 requires immediate revalidation, one Git commit per application, explicit failures, and replayable derived-index updates.
- Assertion lifecycle vocabulary is `candidate`, `hypothesis`, `active`, `disputed`, and `deprecated`.

## Approach

Extend the existing proposal pipeline with standalone Dispute Markdown records and two proposal kinds: `dispute_creation` and `dispute_resolution`. This keeps the Dispute Page as durable authority while SQLite remains a derived projection. Embedding disputes only in Wiki Page frontmatter was rejected because it would lose standalone lifecycle and history. Direct Dispute Page creation was rejected because it bypasses human review and ADR-0026.

## Data model

`DisputePageDocument` has deterministic frontmatter and sections:

```yaml
dispute_id: disp_...
title: ...
status: open
sensitivity: internal
side_a_assertion_id: as_...
side_b_assertion_id: as_...
resolution: null
selected_assertion_id: null
created_at: ...
updated_at: ...
citations:
  - chunk_set_id: ...
    chunk_id: ...
    content_sha256: ...
```

Body sections are Conflict, Evidence, Temporal Scope, Resolution, and Lifecycle History. Parsing validates IDs, controlled status/outcome values, timestamps, citation identity, and the invariant that `selected_assertion_id`, when present, is one of the two sides. Rendering is deterministic so proposals can carry complete before/after snapshots.

A Dispute requires at least one complete `CitationReference`. Dispute-specific citations must be unique and resolve through the existing citation validator before drafting and again before approval. Existing evidence on both Assertions remains visible through their own read views.

## Proposal flow

### Creation

`create_dispute` validates that both IDs exist, each resolves to exactly one canonical Assertion on an active Wiki Page, the IDs are distinct, neither canonical text duplicates another canonical Assertion, both are currently `active`, no `open` or `resolving` dispute already contains the same unordered pair, and at least one supplied citation resolves. Nonexistent Assertions, duplicate canonical ownership, and missing evidence fail safely before drafting. Approval revalidates every condition against current Git HEAD.

Drafting commits only the proposal. Approval atomically creates the Dispute Page, changes both Assertion block statuses from `active` to `disputed`, updates the proposal projection, and makes one Git commit. The resulting dispute status is `open`.

### Lifecycle and resolution

`create_dispute_resolution` snapshots the current dispute and every affected Wiki Page. Its target status has these controlled transitions:

- `open -> resolving`: no outcome is required.
- `open|resolving -> resolved`: a required outcome is recorded.
- `open|resolving -> obsolete`: implementation derives outcome `resolved_obsolete`; no assertion wins and both sides become `deprecated`.

Resolved and obsolete disputes cannot advance again. Rejected, failed, or stale proposals never partially mutate authority. Approval compares captured dispute and Wiki Page hashes with current Git HEAD state, revalidates assertions and citations, then atomically writes the dispute, affected Wiki Pages, and proposal record.

Outcome semantics are:

| Outcome | Required input | Side effect |
|---|---|---|
| `resolved_for` | `selected_assertion_id` | Selected side becomes `active`; other side becomes `deprecated`. |
| `resolved_against` | `selected_assertion_id` | Selected side becomes `deprecated`; other side becomes `active`. |
| `resolved_synthesis` | Active target Wiki Page, new assertion text, and validated citations | Both originals become `deprecated`; a new active canonical Assertion is created in the same commit. |
| `resolved_temporal` | Temporal scope text | Both sides remain `active`; scope and resolution are recorded on the dispute. |
| `resolved_obsolete` | Derived when target status is `obsolete` | Both sides become `deprecated`. |

For `resolved_for` and `resolved_against`, `selected_assertion_id` means the assertion being upheld or rejected respectively. Synthesis checks new text against every existing canonical Assertion, not only the dispute sides.

## Derived state, API, and UI

Runtime schema advances through an explicit `9 -> 10` migration with a derived `disputes` projection rebuilt from Markdown. Existing schema-9 databases migrate without changing proposal application metadata. Rebuild validates citations, canonical Assertion ownership, and lineage references; repopulates complete dispute views; and preserves proposal application commits.

New read endpoints are `GET /api/v1/disputes` and `GET /api/v1/disputes/{dispute_id}`. `CreateProposalRequest` gains explicitly typed dispute fields rather than reusing unrelated candidate fields. Existing proposal endpoints accept the two new kinds, and OpenAPI documents their requests and schemas. The UI adds dispute catalog/detail, creation, lifecycle, and resolution controls.

## Validation

Core tests cover page round trips, controlled vocabularies, nonexistent Assertions, duplicate canonical ownership, missing evidence, invalid citations, duplicate open/resolving pair refusal, creation application, lifecycle transitions, every outcome, synthesis uniqueness and target validation, terminal immutability, multi-page updates, and atomic failure restore. Runtime tests cover schema 9 migration to 10, restart, complete dispute projection rebuild, citation/lineage validation, and preservation of application commit metadata. Server tests cover list/detail filtering, typed proposal requests, proposal kinds, sensitive boundaries, and OpenAPI. Frontend tests cover dispute catalog/detail and proposal controls. Replay tests cover crash after commit and full index rebuild.
