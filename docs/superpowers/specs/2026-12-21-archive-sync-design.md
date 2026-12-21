# Raw Archive and Metadata Sync Design

## Intent

Implement Issue #14 with Git as the portable authority for Raw manifests and knowledge metadata, WebDAV as the immutable blob store, and the local blob cache as the device-specific residency view. A user can move Original Raw evidence between `active`, `pinned`, and `archived` without deleting durable evidence. Knowledge remains readable on every device even when its Original Raw is remote-only.

## Goals

- Support controlled Raw lifecycle transitions to `active`, `pinned`, and `archived`; never physically delete a Raw manifest or its durable identity.
- Keep `pinned` semantically distinct from `active` in MVP, but use the same default residency policy: both are resident and eligible for default blob synchronization.
- Keep Raw metadata portable in Git. Keep Original Raw blobs in WebDAV and the local device cache, never in Git.
- Make `active` and `pinned` Original Raw artifacts eligible for default device synchronization; leave `archived` artifacts remote-only unless the user explicitly restores them.
- Preserve Source Pages, Wiki Pages, Chunk Sets, Assertions, and citation metadata when an Original Raw is archived.
- Fetch Git metadata periodically and advance only when the local HEAD is an ancestor of the fetched remote HEAD.
- Show Git fast-forward success, local-ahead, divergent/conflict, disabled, and error states. Never automatically push or semantically merge.
- Show Raw lifecycle, device residency, remote availability, restore intent, upload state, and sync state through API and UI.
- Validate every downloaded Original Raw by content SHA-256 and skip a local blob whose hash already matches.
- Bound WebDAV downloads with a configurable maximum artifact size.
- Use a stable, local, per-working-copy Device Identity that is not synchronized through Git.

## Non-Goals

- Do not automatically push commits.
- Do not perform merge, rebase, cherry-pick, or conflict resolution.
- Do not delete Raw manifests, durable Raw IDs, Source Pages, Wiki Pages, Chunk Sets, or citation lineage.
- Do not make WebDAV authoritative for manifests.
- Do not synchronize SQLite, graph, FTS, or task projections; they remain rebuildable device-local derivatives.

## Constraints

- Markdown/YAML and Git remain authoritative for manifests. Runtime SQLite remains rebuildable.
- The daemon-wide file lock remains the boundary for background work.
- Content-addressed WebDAV objects are immutable: mismatched hashes fail safely.
- API access remains bearer-authenticated and loopback-only.
- Raw residency changes are operational metadata changes, not semantic knowledge proposals.

## Approaches Considered

1. **Residency Service (selected):** Extend the existing Raw ingestion/storage seam with an explicit residency service and richer WebDAV operations. Git manifests carry lifecycle and restore intent; runtime state carries the device-local residency and sync view. This matches ADR 0002, 0004, 0011, 0025, and 0026.
2. **Proposal-based lifecycle:** Route residency through Change Proposals. This over-audits an operational blob-placement action and adds proposal/review work without improving cross-device safety.
3. **Runtime-only residency:** Store residency only in SQLite. It would be faster, but the state would not survive repository cloning or rebuilds and would not provide portable restore intent.

## Selected Design

### Raw Manifest Contract

Continue using `raw/<raw_id>.yaml` as the Git-authoritative record. Keep API version 1 and extend its lifecycle/storage sections:

```yaml
lifecycle:
  status: archived
  archived_at: 2026-12-21T00:00:00Z
  restore_requests:
    device_01EXAMPLEWORKINGCOPY:
      target_status: active
      requested_at: 2026-12-21T01:00:00Z
storage:
  backend: webdav
  key: raw/<content_sha256>
  upload_state: uploaded
```

`status` remains the controlled vocabulary `active`, `pinned`, or `archived`. `archived_at` is set when entering `archived` and cleared when leaving it. `restore_requests` is a map keyed by the requesting local Device Identity; each entry records the requested `active` or `pinned` state and timestamp. This makes restore intent portable while scoping automatic download to the requesting working copy. Other devices retain the artifact as remote-only. The requesting device clears only its own entry after its cache is resident and the final lifecycle transition commits. Existing manifests without the new optional fields remain valid and default to no restore requests.

The allowed lifecycle state machine is:

```text
active <-> pinned
active | pinned -> archived
archived -> restore_requested(active | pinned) -> active | pinned
```

Changing the restore target while a request is pending replaces that device's request. Requesting a transition to the artifact's current `active`/`pinned` state is rejected as a no-op. Manifest validation requires a recognized lifecycle status, RFC 3339 timestamps, restore targets limited to `active`/`pinned`, valid local Device Identity keys, and no restore request when status is not `archived`.

New WebDAV settings use serde defaults, so a schema-1 `llmcorpus.toml` without `sync_original_raw` or `max_download_bytes` remains valid and receives the documented compatibility behavior and 256 MiB download bound. Existing explicit values are preserved.

### Runtime Schema 11

Raise the runtime schema from 10 to 11. Add a rebuildable device-local projection for each Raw:

- `local_resident: Option<bool>`
- `local_residency_checked_at: Option<timestamp>`
- `remote_available: Option<bool>`
- `remote_checked_at: Option<timestamp>`
- `restore_requested: Option<target_status>`
- `restore_requested_at: Option<timestamp>`
- `device_id: String`
- `sync_state` (`unknown`, `resident`, `remote_only`, `restoring`, `archive_pending`, `error`)
- `last_sync_error: Option<String>`

Also add a singleton Git sync status projection containing:

- `enabled`
- `state` (`disabled`, `idle`, `fetching`, `fast_forwarded`, `local_ahead`, `diverged`, `dirty_worktree`, `error`)
- `local_head`
- `remote_head`
- `ahead_count`
- `behind_count`
- `divergent_paths_json`
- `backup_branch`
- `last_checked_at`
- `last_error`
- `attempt_count`
- `next_retry_at`

Use `Option::None`/`unknown` for an unobserved value; absence of evidence is never treated as confirmed false. Add `no_upstream` and `detached_head` states for missing remote branches and a branchless local work tree. All values are derived from manifests, Git, WebDAV probes/fetches, and the local cache. Rebuild resets device residency, availability, and sync projections, then recomputes local residency from the cache and sets unavailable remote/Git observations to `unknown`. It does not invent successful or failed remote observations; manifests and Git remain authority.

### Device Identity

Introduce a local `device_<ULID>` identity stored outside Git in the runtime home. Runtime initialization or first schema-11 open creates it atomically and reuses it on later starts. It is distinct from `runtime.daemon_id`, which remains a display/status identifier and may legitimately be synchronized through `llmcorpus.toml`. Raw manifest restore requests are keyed by Device Identity, not daemon identity.

Deleting the runtime home intentionally creates a new Device Identity. Old manifest requests for the previous identity remain portable but dormant; they never cause a new identity to download automatically. The API and UI expose such requests as foreign restore intents so a user can cancel them explicitly.

The MVP has explicit cancellation but no adoption of a foreign restore intent. The lifecycle action accepts the known Device Identity key to cancel, and the local UI confirms that the request belongs to a runtime home that is not the current device. A new Device Identity observes an old request as `foreign_restore_requested`; it does not download or clear that request as a side effect of reconciliation.

### Migration and Rebuild

Opening a schema-10 runtime migrates it to schema 11 by creating the Device Identity, the Raw residency projection, and the Git sync projection before rebuilding their values. A database whose major schema is newer than 11 is refused. The runtime and graph tables retain their existing migration path; schema 11 adds tables and columns rather than changing authoritative Markdown or YAML.

An explicit rebuild drops and recreates only derived device-local state, then derives it from the local cache, manifests, and Git. It resets local residency, remote availability, restore-request visibility, upload state, sync observations, errors, and retry state; it never deletes WebDAV objects, Git history, local Git branches, or cached blobs. Rebuild recomputes local residency from the cache, records unknown rather than false for unobserved remote/WebDAV/Git state, and preserves the Device Identity because it is intentionally outside the rebuildable database.

### Residency Operations

Add `RawResidencyService` with operations:

- `set_lifecycle(raw_id, active | pinned | archived)`
- `request_restore(raw_id, target_status)`
- `reconcile_residency()`

`RawResidencyService` shares a process-local authority operation lock with Git sync, manifest commits, and residency reconciliation. The daemon-wide file lock remains the cross-process boundary; this lock prevents races inside one daemon.

Lifecycle transitions:

- `active <-> pinned`: update the manifest and keep the local blob resident.
- `active | pinned -> archived`: verify that the WebDAV object is available, update and atomically commit the YAML, then remove only the local blob cache object after rechecking its recorded storage key/hash.
- `archived -> active | pinned`: write the requesting device's restore intent, create/reuse a bounded retry task, download and hash-verify the artifact, install the cache atomically, then remove that device's restore request and commit the final lifecycle YAML.

A transition is idempotent when the manifest already has the requested state and residency is consistent. Invalid lifecycle values, nonexistent Raw IDs, uncommitted manifests, unavailable remote objects, hash mismatches, oversized downloads, and conflicting concurrent operations fail without deleting evidence or overwriting the cache.

Crash and partial-failure windows are explicitly recoverable:

- **Archive committed but cache deletion failed:** the manifest remains authoritative and `archived`; residency reconciliation retries cache removal. Until removal succeeds, API state is `archived + local_resident`, not silently `remote_only`.
- **Restore intent committed but download failed:** the request and bounded retry task remain visible; the artifact remains `archived`.
- **Restore cache installed but final commit failed:** the cache remains verified and resident; the device's restore request remains visible; reconciliation completes the final commit before clearing it.
- **Download hash mismatch or oversized artifact:** delete only the temporary download, leave the existing cache untouched, and record a retryable/dead-letter error.

### Storage Contract

Extend `RawBlobStorage`:

- `head_original(key) -> Option<RawObjectHead>`
- `get_original(key, expected_content_sha256) -> Result<Vec<u8>, StorageError>`

`head_original` is an availability probe. `get_original` checks the configured size limit before reading, downloads into memory or a bounded temporary buffer, computes SHA-256, and refuses a mismatch before callers install it into the cache. Existing `put_original` behavior remains unchanged. Replace the single `StorageError::Unavailable` with a controlled error model at least including `ObjectNotFound`, `HashMismatch`, `TooLarge`, `Unavailable` (retryable), and `Terminal` (non-retryable). The WebDAV fake used in tests implements all operations and can simulate missing, corrupt, oversized, retryable, and terminal objects.

`webdav.sync_original_raw = false` disables default download and reconciliation of `active`/`pinned` blobs. It does not disable durable capture upload when WebDAV is enabled, and explicit restore remains available. `webdav.max_download_bytes` defaults to 256 MiB.

### Git Fast-Forward Sync

Add `GitSyncService::run_once()` and schedule it from the daemon at `git_sync.interval_seconds`. The service:

1. Runs only when sync is enabled and the configured remote is a valid Git remote.
2. Refuses to alter a work tree with tracked uncommitted changes and reports `dirty_worktree`.
3. Uses a backward-compatible `git_sync.branch` setting, defaulting to `main`; rejects an empty branch and reports `detached_head` when the local work tree has no branch HEAD.
4. Runs `git fetch --prune <remote>`.
5. Compares local HEAD with `<remote>/<configured branch>` using merge-base analysis.
6. Fast-forwards only when local HEAD is an ancestor of the fetched remote HEAD.
7. Reports `local_ahead` when the remote is an ancestor of local HEAD and continues to avoid automatic push.
8. Reports `diverged` and creates a stable `llmcorpus/divergence/<full-head-oid>` backup branch reference for local HEAD, reusing an existing branch that already points at the same HEAD. It does not change the work tree or merge.
9. Records retries, `attempt_count`, and `next_retry_at` in the sync status projection using the existing bounded backoff vocabulary; repeated terminal failures reach `dead_letter`.

For a diverged work tree, MVP UI shows state, local/remote heads, ahead/behind counts, a bounded list of divergent paths, and the stable backup branch. It does not offer automatic merge, rebase, reset, push, or generated shell commands; conflict resolution remains manual in Git and later becomes Human Edit Proposals through normal observation.

`POST /api/v1/sync/run` and the scheduled loop share the same process-local single-flight sync operation lock. Git and WebDAV calls run through blocking workers with explicit timeouts. Remote availability is served from the residency projection with a bounded freshness window rather than probing every Raw on list requests.

Periodic daemon work orders residency reconciliation before Raw ingestion reconciliation so missing `active`/`pinned` blobs are restored before chunk-set reconciliation needs them. On a fast-forwarded device, residency reconciliation downloads missing `active`/`pinned` artifacts when `sync_original_raw` is true and removes local copies of `archived` artifacts unless that device has a pending restore request.

### API and UI

Add authenticated API routes:

- `GET /api/v1/raws` and `GET /api/v1/raws/{raw_id}`: enrich Raw views with lifecycle, local residency, remote availability, restore intent, upload state, and storage key.
- `POST /api/v1/raws/{raw_id}/lifecycle`: apply active/pinned/archived transitions or record restore intent.
- `GET /api/v1/sync/status`: return the cached Git sync projection.
- `POST /api/v1/sync/run`: invoke one synchronous Git sync attempt and return its resulting status.

The UI adds residency and restore controls to Raw cards, plus a Sync panel showing lifecycle state, residency, remote availability, restore intent, Git state, ahead/behind counts, divergent paths, backup branch, and errors. Source and Wiki reading views continue to render without requiring Original Raw download; archived lineage remains inspectable and marks the Original Raw as remote-only.

Residency mutation commits use the existing path-limited Git commit mechanism so unrelated staged files are not included. OpenAPI schemas, error codes, frontend types, and Raw/sync UI contracts are updated together.

Lifecycle mutations use one authenticated endpoint. A synchronous `active`/`pinned`/`archive` transition returns `200 OK` and the updated Raw view after the manifest and local cache have reached the documented state. A restore request returns `202 Accepted` with the updated Raw view while the bounded restore task continues. `cancel_restore` returns `200 OK` after its manifest commit succeeds and does not wait for unrelated residency work. Idempotent no-op transitions are rejected with `raw_lifecycle_noop`; invalid values, impossible transitions, unknown restore targets, and unknown Device Identity keys use `raw_lifecycle_invalid`; a missing Raw uses HTTP 404; an uncommitted or conflicting manifest uses `raw_manifest_conflict`; a concurrently running lifecycle operation uses HTTP 409 with `raw_lifecycle_busy`; missing, oversized, hash-mismatched, retryable-unavailable, and terminal storage failures use their explicit storage error codes rather than a generic server error.

### Test Doubles

WebDAV tests target the `RawBlobStorage` seam with a fake that shares the production contract: a content-addressed in-memory or temporary-file store plus per-object controls for missing, corrupt, oversized, retryable-unavailable, and terminal failures. Temporary bare Git repositories exercise fetch, fast-forward, local-ahead, diverged, missing-upstream, and detached-head paths. API and UI tests consume the same service seams; no production code switches to a storage API that the fake cannot model.

### Failure and Recovery

- WebDAV upload/download failures reuse bounded retry/dead-letter task behavior and preserve the previous manifest/cache state.
- Restore intent survives process restart and Git clone because it is committed to the manifest.
- A remote object with the same key but a different hash fails and is never written into the local cache.
- A non-fast-forward remote never resets, rebases, merges, or overwrites local work; its divergent paths and backup branch remain visible for human action.
- Index rebuild treats missing archived blobs as expected remote-only state, not corruption.

## Builder Discretion

- Exact runtime table/column names and migration helpers.
- Exact divergent-path display limit and truncation behavior.
- Whether WebDAV `head_original` uses ETag, content length, or HTTP status only; correctness must not depend on an untrusted ETag as a content hash.
- Service module split between `raw_residency.rs`, `sync.rs`, or a small combined module.

## Acceptance Coverage

Tests will use temporary Git remotes and WebDAV fakes to cover:

- archive/pin/activate idempotence and invalid transitions;
- archived metadata readable while its blob is omitted locally;
- Source/Wiki/read views remain available with archived lineage;
- default active/pinned restore and archived omission during residency reconciliation;
- restore intent persistence, bounded retry, hash mismatch rejection, and remote availability;
- periodic/manual fast-forward success, local-ahead, divergence, detached/no-upstream, dirty worktree, retry/dead-letter, and status;
- API contracts and UI residency/sync display.
