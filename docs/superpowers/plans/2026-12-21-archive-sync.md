# Raw archive and metadata sync implementation plan

**Goal:** Add portable Raw residency and restore intent, device-scoped original-artifact sync, safe WebDAV archive/restore operations, fast-forward-only Git sync, and API/UI visibility.

**Architecture:** Keep YAML manifests and Git authoritative for lifecycle/restore intent. Add schema-11 device-local projections for residency and sync. Extend the storage seam with controlled availability/download errors. Introduce residency and Git sync services that share an in-process authority lock. Expose lifecycle/sync APIs and React controls.

**Tech Stack:** Rust/Tokio/Axum, serde/serde_yaml, SQLite, Git CLI, reqwest WebDAV, React/TypeScript.

**Spec:** `docs/superpowers/specs/2026-12-21-archive-sync-design.md`

## Global Constraints

- Portable lifecycle statuses remain `active`, `pinned`, and `archived`.
- Never delete Raw manifests, Stable IDs, Source/Wiki pages, citation lineage, WebDAV objects, or Git history.
- `pinned` is distinct from `active`, but both use the same default residency policy.
- Restore download is asynchronous, bounded, hash-verified, and scoped to the requesting Device Identity.
- Foreign restore intents are visible and explicitly cancellable, never adopted or automatically downloaded.
- Git advances only by fast-forward and never pushes, merges, rebases, resets, or resolves conflicts.
- Rebuild resets observed device-local state; absence of evidence is unknown, not false.

---

### Task 1: Storage error and WebDAV contract

**Files:**

- Modify: `crates/core/src/storage.rs`
- Test: `crates/core/tests/raw_ingestion.rs`

**Interfaces:**

```rust
pub enum StorageError {
    ObjectNotFound,
    HashMismatch,
    TooLarge,
    Unavailable(String),
    Terminal(String),
}

pub struct RawObjectHead;
pub trait RawBlobStorage: Send + Sync {
    fn head_original(&self, key: &str) -> Result<Option<RawObjectHead>, StorageError>;
    fn get_original(&self, key: &str, expected_content_sha256: &str)
        -> Result<Vec<u8>, StorageError>;
}
```

- [ ] Add controlled storage errors and update existing implementations/matches.
- [ ] Add `head_original` and bounded, SHA-256-verifying `get_original`.
- [ ] Honor `max_download_bytes`; delete only temporary download data on mismatch/oversize.
- [ ] Extend `MemoryStorage`, test fakes, and production WebDAV behavior for missing, corrupt, oversized, retryable, and terminal objects.

### Task 2: Device identity and schema 11 projection

**Files:**

- Create: `crates/core/src/device.rs`
- Modify: `crates/core/src/runtime.rs`, `crates/core/src/lib.rs`
- Test: `crates/core/tests/system_shell.rs`

**Interfaces:**

```rust
pub struct DeviceIdentity;
pub struct RawResidencyRecord;
pub struct GitSyncStatus;
impl RuntimeStore {
    pub fn device_id(&self) -> Result<String, ConfigError>;
    pub fn save_raw_residency(&self, record: &RawResidencyRecord) -> Result<(), ConfigError>;
    pub fn list_raw_residency(&self) -> Result<Vec<RawResidencyRecord>, ConfigError>;
    pub fn save_git_sync_status(&self, status: &GitSyncStatus) -> Result<(), ConfigError>;
    pub fn git_sync_status(&self) -> Result<Option<GitSyncStatus>, ConfigError>;
}
```

- [ ] Add `device_<ULID>` creation under the runtime home outside Git and reuse it across restarts.
- [ ] Raise runtime schema 10 to 11; add Raw residency and singleton Git sync projections.
- [ ] Migrate schema-10 databases, reject newer schemas, and preserve existing knowledge/runtime data.
- [ ] Rebuild/reset observations to unknown, recompute local residency from cache, and preserve Device Identity.

### Task 3: Portable Raw lifecycle manifest contract

**Files:**

- Modify: `crates/core/src/ingestion.rs`, `crates/core/src/repo.rs`
- Test: `crates/core/tests/raw_ingestion.rs`

**Interfaces:**

```rust
pub enum RawTargetStatus;
pub struct RawRestoreRequest;
pub struct RawLifecycleSection;
pub fn parse_raw_manifest(content: &str) -> Result<RawManifest, ConfigError>;
pub fn render_raw_manifest(manifest: &RawManifest) -> String;
```

- [ ] Extend lifecycle YAML with `archived_at`, `restore_requests`, target status, and requested timestamp.
- [ ] Key restore requests by Device Identity and validate RFC 3339 timestamps, target status, and state invariants.
- [ ] Support replacing the local request, explicit cancellation, and rejection of no-op/invalid transitions.
- [ ] Commit only the touched Raw manifest path; test existing schema-1 config and manifests without new fields.

### Task 4: Raw residency service

**Files:**

- Create: `crates/core/src/raw_residency.rs`
- Modify: `crates/core/src/lib.rs`
- Test: `crates/core/tests/raw_residency.rs`

**Interfaces:**

```rust
pub struct RawResidencyService;
pub enum RawLifecycleAction;
impl RawResidencyService {
    pub fn set_lifecycle(&self, raw_id: &str, target: RawTargetStatus) -> Result<RawResidencyRecord, ResidencyError>;
    pub fn request_restore(&self, raw_id: &str, target: RawTargetStatus) -> Result<RawResidencyRecord, ResidencyError>;
    pub fn cancel_restore(&self, raw_id: &str, device_id: &str) -> Result<RawResidencyRecord, ResidencyError>;
    pub fn reconcile(&self) -> Result<(), ResidencyError>;
}
```

- [ ] Add the authority operation lock shared by lifecycle mutation, restore reconciliation, and Git sync.
- [ ] Verify remote availability before archive; commit manifest before deleting only the verified local cache object.
- [ ] Write restore intent before asynchronous bounded download; install verified cache atomically; then clear only the requesting request in a final commit.
- [ ] Reconcile crash windows for archive deletion, failed restore, installed-but-uncommitted cache, and bad downloads.
- [ ] Honor `sync_original_raw=false` for default active/pinned downloads while allowing capture upload and explicit restore.

### Task 5: Git fast-forward sync service

**Files:**

- Create: `crates/core/src/git_sync.rs`
- Modify: `crates/core/src/config.rs`, `crates/core/src/lib.rs`
- Test: `crates/core/tests/git_sync.rs`

**Interfaces:**

```rust
pub struct GitSyncService;
impl GitSyncService {
    pub fn run_once(&self) -> Result<GitSyncStatus, SyncError>;
}
```

- [ ] Add serde-default `git_sync.branch` compatibility and validate interval/remote/identity constraints.
- [ ] Implement dirty-worktree refusal, detached-head/no-upstream states, fetch, merge-base analysis, and fast-forward-only update.
- [ ] Detect local-ahead/diverged work, create/reuse `llmcorpus/divergence/<full-head-oid>`, and capture bounded divergent paths.
- [ ] Share single-flight execution, record explicit timeouts, retry count/backoff, terminal dead-letter, and final status.
- [ ] Schedule periodic execution without automatic push or worktree mutation during divergence.

### Task 6: Reading and API contracts

**Files:**

- Modify: `crates/core/src/reading.rs`, `crates/server/src/lib.rs`, `crates/server/assets/openapi.json`
- Test: `crates/server/tests/raw_residency_api.rs`, `crates/server/tests/git_sync_api.rs`

**Interfaces:**

```rust
pub struct RawView;
pub struct SyncStatusView;
pub struct RawLifecycleRequest;
```

- [ ] Enrich Raw catalog/detail with lifecycle, residency, availability, restore intent, upload state, and storage key.
- [ ] Add `GET /api/v1/raws/{raw_id}` lifecycle visibility and `POST /api/v1/raws/{raw_id}/lifecycle`.
- [ ] Return 200 for synchronous lifecycle/cancel actions and 202 for accepted restore requests.
- [ ] Add `GET /api/v1/sync/status` and synchronous-attempt `POST /api/v1/sync/run`.
- [ ] Update OpenAPI schemas/enums/errors and enforce bearer authentication and loopback-only service behavior.

### Task 7: Web UI

**Files:**

- Modify: `frontend/src/App.tsx`
- Create: `frontend/src/rawSync.test.tsx`

- [ ] Add Raw residency controls for pin, archive, restore, request replacement, and explicit foreign-request cancellation.
- [ ] Show resident/remote-only/restoring/error states and distinguish unknown from confirmed-unavailable.
- [ ] Add a Sync panel with Git state, heads, ahead/behind, bounded divergent paths, backup branch, errors, and manual run.
- [ ] Keep conflict surfaces informational; do not add merge/rebase/reset/push buttons or generated shell commands.
- [ ] Normalize non-catalog query responses defensively and test loading/error/success interactions.

### Task 8: End-to-end integration coverage

**Files:**

- Test: `crates/core/tests/raw_residency.rs`, `crates/core/tests/git_sync.rs`, `crates/server/tests/raw_residency_api.rs`

- [ ] Use temporary bare Git remotes and a contract-compatible WebDAV fake; never touch the user repository remote.
- [ ] Cover active/pinned default residency, archived omission, portable restore intent, foreign dormancy, bounded retries, hash mismatch, oversize, and terminal failure.
- [ ] Cover fast-forward, local-ahead, divergence with backup branch, dirty worktree, detached/no-upstream, retry/dead-letter, and status persistence.
- [ ] Cover schema migration, rebuild identity preservation, restart recovery, API status codes, auth, and error envelopes.

### Task 9: Full delivery check

- [ ] Run targeted frontend and Rust tests, then `bash scripts/check.sh`.
- [ ] Rebuild `frontend/dist` and include deterministic assets in the eventual implementation commit.
- [ ] Verify Issue #14 acceptance checkboxes and record command summaries before requesting commit/push approval.
- [ ] Keep all Git publication actions pending explicit user confirmation.

## Self-review

- The plan separates portable Git authority, immutable WebDAV blobs, and rebuildable device projections.
- All partial archive/restore windows have recovery behavior and visible status.
- Restore intent cannot leak download authority across Device Identities.
- Git safety, API contracts, UI safety, migration, rebuild, integration tests, and full repository checks are explicitly covered.
