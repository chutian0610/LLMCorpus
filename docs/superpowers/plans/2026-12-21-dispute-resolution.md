# Dispute resolution implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add proposal-governed Assertion disputes with standalone Markdown authority and atomic resolution.

**Architecture:** Store disputes at `disputes/<dispute_id>.md`; project them into SQLite schema 10; extend the proposal pipeline for creation, lifecycle, and outcome application; expose catalog/detail APIs and UI controls.

**Tech Stack:** Rust/Tokio/Axum, serde/serde_yaml, Git CLI integration, SQLite projections, React/TypeScript PWA.

**Spec:** `docs/superpowers/specs/2026-12-21-dispute-resolution-design.md`

## Global Constraints

- Dispute Stable ID prefix: `disp_`.
- Dispute statuses: `open`, `resolving`, `resolved`, `obsolete`.
- Outcomes: `resolved_for`, `resolved_against`, `resolved_synthesis`, `resolved_temporal`, `resolved_obsolete`.
- Never delete or rename either side or its Stable ID.
- One application creates one Git commit and one idempotent index update.

---

### Task 1: Dispute Markdown module

**Files:**

- Create: `crates/core/src/disputes.rs`
- Modify: `crates/core/src/lib.rs`
- Test: `crates/core/tests/disputes.rs`

**Interfaces:**

```rust
pub const DISPUTE_ID_PREFIX: &str = "disp_";
pub const DISPUTE_STATUSES: [&str; 4];
pub const DISPUTE_OUTCOMES: [&str; 5];
pub struct DisputePageDocument;
pub fn parse_dispute_page(content: &str) -> Result<DisputePageDocument, ConfigError>;
pub fn render_dispute_page(document: &DisputePageDocument) -> String;
pub fn list_dispute_documents(repository: &Path) -> Result<Vec<DisputePageDocument>, ConfigError>;
```

- [ ] Implement structured frontmatter and required body sections.
- [ ] Validate Stable IDs, statuses, outcomes, side selection, timestamps, and non-empty unique citations.
- [ ] Implement deterministic render/list helpers.
- [ ] Add page round-trip and invalid-state tests.

### Task 2: Runtime projection

**Files:**

- Modify: `crates/core/src/runtime.rs`, `crates/core/src/knowledge_index.rs`
- Test: `crates/core/tests/disputes.rs`, `crates/core/tests/search.rs`

**Interfaces:**

```rust
pub struct DisputeRecord;
impl RuntimeStore {
    pub fn save_dispute(&self, record: &DisputeRecord) -> Result<(), ConfigError>;
    pub fn list_disputes(&self) -> Result<Vec<DisputeRecord>, ConfigError>;
}
```

- [ ] Add explicit schema `9 -> 10` migration and `disputes` projection storage.
- [ ] Rebuild complete dispute views from Markdown and validate citations, ownership, and lineage.
- [ ] Preserve proposal application metadata during migration and rebuild.
- [ ] Test schema-9 restart, schema-10 restart, rebuild, and incompatible-schema rejection.

### Task 3: Dispute creation proposal

**Files:**

- Modify: `crates/core/src/proposals.rs`
- Test: `crates/core/tests/promotion.rs`

**Interfaces:**

```rust
pub struct DisputeCreationRequest {
    pub title: String,
    pub side_a_assertion_id: String,
    pub side_b_assertion_id: String,
    pub temporal_scope: Option<String>,
    pub citations: Vec<CitationReference>,
    pub reason: Option<String>,
    pub actor: String,
}
```

- [ ] Add `dispute_creation` proposal kind and explicitly typed server/OpenAPI request fields.
- [ ] Validate nonexistent Assertions, duplicate canonical ownership, active status, distinct sides, missing evidence, citation identity, and duplicate open/resolving pair.
- [ ] Apply dispute creation, side status transitions, and proposal projection in one commit.
- [ ] Test each refusal, atomic failure restore, replay, and rebuild.

### Task 4: Dispute resolution proposal

**Files:**

- Modify: `crates/core/src/proposals.rs`
- Test: `crates/core/tests/promotion.rs`

**Interfaces:**

```rust
pub enum DisputeResolutionOutcome;
pub enum DisputeTargetStatus;
pub struct DisputeResolutionRequest;
pub struct DisputeSynthesisAssertion;
```

- [ ] Add `dispute_resolution` and transitions `open -> resolving`, `open|resolving -> resolved`, and `open|resolving -> obsolete`.
- [ ] Derive `resolved_obsolete` for obsolete transitions and deprecate both sides.
- [ ] Implement all five outcomes, selected-side validation, and terminal-state immutability.
- [ ] For synthesis, validate an active target page and global canonical text uniqueness, generate `as_`, require citations, create the assertion, and deprecate both originals.
- [ ] Test every outcome, invalid transition, multi-page update, failure restore, and replay.

### Task 5: Reading and API contracts

**Files:**

- Modify: `crates/core/src/reading.rs`, `crates/server/src/lib.rs`, `crates/server/assets/openapi.json`
- Test: `crates/server/tests/dispute_api.rs`

**Interfaces:**

```rust
pub struct DisputeView;
pub struct DisputeCatalog;
impl ReadingService {
    pub fn disputes(&self) -> Result<DisputeCatalog, ConfigError>;
    pub fn dispute(&self, dispute_id: &str) -> Result<Option<DisputeView>, ConfigError>;
}
```

- [ ] Return side assertion views, evidence anchors, lineage, resolution, temporal scope, and history.
- [ ] Add `GET /api/v1/disputes` and `GET /api/v1/disputes/{dispute_id}`.
- [ ] Route new proposal kinds through existing approval/rejection endpoints.
- [ ] Update OpenAPI request and response schemas.
- [ ] Test catalog/detail, filtering, proposal lifecycle, sensitive boundary, and API errors.

### Task 6: Web UI

**Files:**

- Modify: `frontend/src/App.tsx`
- Create: `frontend/src/disputes.test.tsx`

- [ ] Add a Disputes panel separate from ordinary Assertions.
- [ ] Render statuses, outcomes, sides, evidence, temporal scope, history, and proposal linkage.
- [ ] Add creation, resolving transition, resolution, and obsolete controls.
- [ ] Test mocked creation, lifecycle, and resolution interactions.

### Task 7: Full delivery check

- [ ] Run `bash scripts/check.sh`.
- [ ] Rebuild and include deterministic frontend assets.
- [ ] Confirm Rust, frontend, OpenAPI, and embedded-bundle checks all pass.
- [ ] Prepare local evidence for PR review.

## Self-review

- Nonexistent assertions, duplicate ownership, missing evidence, every outcome, lifecycle transitions, terminal immutability, atomic Git behavior, replay, schema migration, API, UI, and rebuild are covered.
- Original content and lineage remain immutable; only controlled status fields change.
- Proposal requests are explicit rather than overloaded candidate fields.
