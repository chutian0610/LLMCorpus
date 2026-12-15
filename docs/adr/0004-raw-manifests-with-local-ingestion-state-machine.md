# Separate Raw artifacts, Raw manifests, and the local ingestion state machine

Raw artifacts contain captured evidence and can be large, so they do not belong in Git. We decided to store Raw artifacts in WebDAV plus the local blob cache, while Git stores immutable Raw manifests that point to a Raw by stable id, content hash, size, origin, and capture time. Runtime ingestion states live in a local SQLite-backed state machine and are not committed to Git on every transition.

If the local queue is lost, the system rebuilds work idempotently from Git Raw manifests, Readable Raw artifacts, and existing Source references. A Raw hash must not produce duplicate Sources within the current Knowledge Base; repeated processing must not duplicate Assertions or Citation Anchors.
