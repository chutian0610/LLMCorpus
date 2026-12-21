# Area hints design

## Intent

Let governed extraction propose topical structure without letting model output become authoritative taxonomy. A user confirms Candidate Areas through Change Proposals and assigns Source or Wiki classification through reviewed proposals. Area identity stays storage-independent.

## Goals

- Capture optional Candidate Area and Candidate Topic hints with stable candidate IDs, confidence, inclusion criteria, aliases, Chunk evidence, and Source/Extraction lineage.
- Preserve the distinction between model hints and human-confirmed Areas in API and UI.
- Promote one Candidate Area at a time through the existing proposal review and atomic application model.
- Store confirmed Areas as Git-authoritative `areas/<area_id>.md` records.
- Allow classification changes without moving Source or Wiki files or changing Stable IDs.
- Allow an empty primary Area and cross-Area Topics.
- Exclude Candidate Areas from confirmed browsing, default graph, and lifecycle-filtered confirmed knowledge views.

## Non-goals

- No automatic merge, rename, split, retirement, or file movement.
- No free-form taxonomy JSON that bypasses Markdown governance.
- No requirement that every Source or Wiki Page have a primary Area.

## Constraints

- ADR-0013 requires human-approved semantic Area changes and stable identity paths.
- ADR-0014 fixes `areas/<area_id>.md` and durable page content.
- ADR-0020 says model output proposes candidates only; it never writes authoritative records.
- ADR-0030 says each promotion proposal must revalidate, apply atomically, and support index replay.

## Approach

The selected approach extends Source extraction with structured candidate hints and adds a Markdown Area module. It keeps model hints attached to their Source lineage, uses Git-authoritative Area Pages for confirmed taxonomy, and routes every mutation through the existing ProposalService.

Alternative runtime-only taxonomy was rejected because it would split authority between SQLite and Markdown. Reusing plain `candidate_classifications` was rejected because strings cannot carry candidate identity, confidence, evidence, status, or promotion lineage.

## Data model

`SourceRecord` gains optional `candidate_area_hints` and `candidate_topic_hints`. Each hint has a generated stable candidate ID, title, aliases, confidence, inclusion criteria, citations, extraction ID, lifecycle state, and optional promoted Area ID. Source lineage remains implicit through the owning Source ID and explicit through the hint extraction ID.

For this MVP, Candidate Topics are reviewable metadata hints, not independently confirmed taxonomy objects. The assignment proposal confirms the exact topic labels written to Source or Wiki frontmatter. A future issue may introduce a controlled Topic vocabulary; this design does not create Topic Pages.

Existing `candidate_classifications` strings remain readable and rendered for backward compatibility. They are not migrated or reinterpreted as Area hints. New extraction records that produce hints use structured arrays.

Candidate IDs use `carea_` for Candidate Areas and `ctopic_` for Candidate Topics. Hint lifecycles reuse the existing controlled candidate vocabulary: `new`, `validated`, `proposed`, `accepted`, `rejected`, and `suspected_duplicate`; only the first three are promotable. Re-extraction produces new immutable hints and Stable IDs rather than updating an old hint. Repeated extraction of unchanged content remains deduplicated by the existing Raw/Source pipeline.

`ModelExtractionOutput` accepts these hints as optional arrays so old Source Pages and old model responses remain readable. The prompt instructs the model to use hints only when supported by cited chunks. Empty hint arrays render no extra sections.

An `AreaPageDocument` has structured frontmatter and sections for purpose, inclusion criteria, aliases in frontmatter, related pages, candidate lineage, and lifecycle history. Parsing validates stable identity, title, status, timestamps, and section layout. Rendering is deterministic.

## Governance flow

1. Extraction stores Candidate Area/Topic hints on the Source Page and indexes them as candidates in runtime projections.
2. Read APIs return confirmed Areas and candidate hints in separate fields/objects.
3. A reviewer requests `candidate_area_promotion` for one candidate hint.
4. Drafting validates confidence, status, citation membership, title/alias collisions, and optional target-Area confirmation.
5. Approval revalidates against current Git state, then atomically writes/updates the Area Page, updates the Source hint state, updates the proposal record, and creates one commit.
6. `area_assignment` proposals update only `primary_area` and `topics` frontmatter on one existing Source or Wiki Page. Approval compares captured before/after hashes and applies atomically.
7. Index replay rebuilds projections from committed Markdown without producing a second promotion commit.

Promotion to an existing Area records confirmation, lineage, and history on that Area; it does not silently change the existing title, aliases, inclusion criteria, or related pages. If a title or alias collides with a confirmed Area, drafting succeeds only when the request explicitly names that Area as `target_area_id`; otherwise it fails with duplicate guidance. Concurrent proposals remain independently reviewable: an Area promotion refuses a candidate with another open proposal, while a stale assignment proposal becomes obsolete because its captured content hash no longer matches.

Evidence proves that the hint exists in the supplied context; it does not need to literally contain every title, alias, or criteria phrase. All citations must resolve to the dispatched Chunk Set and pass existing citation validation.

## API and UI

- `GET /api/v1/areas` returns confirmed Area views, Candidate Area hints, and Candidate Topic hints separately.
- `GET /api/v1/areas/{area_id}` returns one confirmed Area view with aliases, inclusion criteria, related pages, status, history, and candidate lineage.
- The proposal creation endpoint supports `candidate_area_promotion` and `area_assignment`.
- The Area UI shows confirmed records and model hints in separate sections and exposes the promotion proposal link.

## Validation

Core tests will cover extraction parsing/rendering, hint citation rejection, promotion drafting/application/replay, duplicate title and alias detection, assignment proposal behavior, stable paths, lifecycle filtering, and index rebuild. Server tests will cover Area reads, promotion, assignment, duplicate refusal, and candidate exclusion. Frontend tests will cover the confirmed/candidate distinction and Area details.
