# Use Git for text/metadata and WebDAV for immutable Raw blobs

The system must support long-term growth to at least 10,000 Sources, portable Markdown synchronization, selective retrieval of large source artifacts, and auditable text changes. We decided to use Git as the authoritative versioning layer for Wiki Pages, Source manifests, Raw manifests, and configuration, while WebDAV stores immutable content-addressed Raw artifacts. This avoids putting large binary history in Git while keeping human-readable knowledge portable.

Wiki Pages and manifests always sync across devices. Active and pinned Raw artifacts sync by default; archived Raw artifacts remain in WebDAV and are fetched on demand by `raw_id`. Wiki Pages are never archived away from the active knowledge layer. SQLite, vector, graph, and queue indexes stay local and are rebuilt from Markdown. Synchronization must skip an existing blob with the same hash and fail on an unexpected hash mismatch rather than overwrite.
