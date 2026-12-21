# Area hints implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Turn extraction hints into reviewable Candidate Areas/Topics and human-confirmed Area Pages.

**Architecture:** Keep hints on Source Pages as immutable lineage-bearing records; store confirmed Areas as Git-authoritative `areas/<area_id>.md`; route promotion and classification changes through atomic proposals and derived-index rebuilds.

**Tech Stack:** Rust/Tokio/Axum, serde/serde_yaml, SQLite projections, React/TypeScript PWA.

**Spec:** `docs/superpowers/specs/2026-12-17-area-hints-design.md`

## Global Constraints

- Candidate IDs: `carea_` and `ctopic_`; confirmed Area IDs: `area_`.
- Confirmed Area path: `areas/<area_id>.md`.
- Hint lifecycle: `new`, `validated`, `proposed`, `accepted`, `rejected`, `suspected_duplicate`; only first three may be proposed.
- Existing Source/Wiki file paths and Stable IDs never change during classification.
- Candidate hints never mutate knowledge; only proposals do.

---

### Task 1: Structured hints and Area records

**Files:**

- Modify: `crates/core/src/extraction.rs`
- Create: `crates/core/src/areas.rs`
- Modify: `crates/core/src/lib.rs`
- Test: `crates/core/tests/extraction.rs`, `crates/core/tests/areas.rs`

**Interfaces:**

```rust
pub struct CandidateAreaHint {
    pub candidate_area_id: String,
    pub title: String,
    pub aliases: Vec<String>,
    pub confidence: f64,
    pub inclusion_criteria: String,
    pub citations: Vec<CitationReference>,
    pub extraction_record_id: String,
    pub lifecycle_status: String,
    pub promoted_area_id: Option<String>,
}

pub struct CandidateTopicHint {
    pub candidate_topic_id: String,
    pub title: String,
    pub confidence: f64,
    pub citations: Vec<CitationReference>,
    pub extraction_record_id: String,
    pub lifecycle_status: String,
}

pub struct AreaPageDocument { pub frontmatter: AreaPageFrontmatter, /* body fields */ }
pub fn parse_area_page(content: &str) -> Result<AreaPageDocument, ConfigError>;
pub fn render_area_page(document: &AreaPageDocument) -> String;
pub fn list_area_documents(repository: &Path) -> Result<Vec<AreaPageDocument>, ConfigError>;
```

- [ ] Add optional `candidate_area_hints` and `candidate_topic_hints` to `SourceRecord` and `ModelExtractionOutput` with `serde(default)`.
- [ ] Validate hint confidence, non-empty titles, extraction IDs, and citations against the dispatched Chunk Set.
- [ ] Render and parse `Candidate Areas`, `Candidate Topics`, and backward-compatible `Candidate Classifications`.
- [ ] Add deterministic Area Page render/parse/list helpers.
- [ ] Run `cargo test -p llmcorpus-core --test extraction --test areas`.

### Task 2: Candidate Area promotion

**Files:**

- Modify: `crates/core/src/proposals.rs`
- Test: `crates/core/tests/promotion.rs`

**Interfaces:**

```rust
pub struct CandidateAreaPromotionRequest {
    pub candidate_area_id: String,
    pub target_area_id: Option<String>,
    pub reason: Option<String>,
    pub actor: String,
}
```

- [ ] Implement proposal drafting that validates hint state, confidence, citations, source lineage, and open-proposal uniqueness.
- [ ] Detect duplicate titles/aliases; permit collision only with an explicit matching `target_area_id`.
- [ ] Implement approval, atomic write, Source hint transition, proposal projection, and replay.
- [ ] Verify failure restores Git HEAD and file contents.
- [ ] Run `cargo test -p llmcorpus-core --test promotion`.

### Task 3: Area assignment proposals

**Files:**

- Modify: `crates/core/src/proposals.rs`
- Test: `crates/core/tests/promotion.rs`

**Interfaces:**

```rust
pub struct AreaAssignmentRequest {
    pub object_id: String,
    pub primary_area_id: Option<String>,
    pub topics: Vec<String>,
    pub reason: Option<String>,
    pub actor: String,
}
```

- [ ] Add `area_assignment` proposal kind and request parsing.
- [ ] Draft before/after snapshots by editing only `primary_area` and `topics` in Source or Wiki frontmatter.
- [ ] Approval validates target Area status, current content hash, and HEAD drift; stale proposals become obsolete.
- [ ] Verify empty primary Area and overlapping Topics are accepted while file path and Stable ID are unchanged.
- [ ] Run `cargo test -p llmcorpus-core --test promotion`.

### Task 4: Derived index, reading, and API contracts

**Files:**

- Modify: `crates/core/src/knowledge_index.rs`, `crates/core/src/reading.rs`, `crates/server/src/lib.rs`, `crates/server/assets/openapi.json`
- Test: `crates/server/tests/search_api.rs`, `crates/server/tests/source_api.rs`, `crates/server/tests/proposal_api.rs`

**Interfaces:**

```rust
pub struct AreaView { /* identity, title, aliases, status, criteria, related pages, history, lineage */ }
pub struct CandidateAreaSummary { /* hint plus source_id */ }
pub struct CandidateTopicSummary { /* hint plus source_id */ }
```

- [ ] Index confirmed Area Pages and Source hints; exclude hints from confirmed Area search/graph.
- [ ] Add reading methods for confirmed Area browsing, Area detail, Candidate Area summaries, and Candidate Topic summaries.
- [ ] Expose `GET /api/v1/areas`, `GET /api/v1/areas/{area_id}`, and the two new proposal kinds.
- [ ] Update OpenAPI request/response schemas.
- [ ] Run `cargo test --workspace --locked`.

### Task 5: Web UI

**Files:**

- Modify: `frontend/src/App.tsx`, `frontend/src/areas.test.tsx`

**Interfaces:**

- Consumes `/api/v1/areas` response: `areas`, `candidate_areas`, `candidate_topics`.
- Renders proposal IDs from `candidate_area_promotion` responses.

- [ ] Add an Areas panel with separate confirmed and candidate sections.
- [ ] Show status, aliases, inclusion criteria, related pages, confidence, Source lineage, and proposal linkage.
- [ ] Add promotion and assignment controls using the existing proposal API envelope.
- [ ] Run `cd frontend && npm test -- areas.test.tsx && npm run build`.

### Task 6: Full delivery check

**Files:**

- Modify: only generated dist and docs outstanding from earlier tasks.

- [ ] Run `bash scripts/check.sh`.
- [ ] Confirm working tree contains source plus reproducibly rebuilt frontend assets.
- [ ] Prepare PR evidence from test output.

## Self-review

- Extraction capture, promotion, duplicate detection, assignment, lifecycle filtering, immovable paths, rebuild behavior, API, and UI are covered by Tasks 1–6.
- Existing classification compatibility is covered in Task 1.
- Candidate-only browsing and graph exclusion are covered by Tasks 2 and 4.
- OpenAPI and embedded assets are covered by Tasks 4 and 5.
