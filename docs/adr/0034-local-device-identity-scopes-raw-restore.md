# Scope Raw restore intent by a local Device Identity

A Raw manifest is the portable authority for lifecycle and restore intent, but the device that requested a restore cannot be identified by `runtime.daemon_id`: configuration is synchronized through Git, so two working copies can legitimately carry the same daemon identifier and a cloned copy must not inherit another device's download decision. Restore requests therefore use a local `device_<ULID>` identity stored in the runtime home. The identifier is created once for a working copy, is not synchronized, and survives database rebuilds. Deleting the runtime home intentionally creates a new identity.

Restore intent remains in the Git manifest so it survives a device going offline and a repository being cloned. Automatic download is scoped to the matching Device Identity; a new or different device observes an unmatched request as foreign and leaves it dormant. The MVP lets the local user cancel a foreign request explicitly, but does not adopt it automatically.

The device-specific cache and runtime projections remain rebuildable derivatives. A rebuild resets observed residency, availability, upload, and sync state instead of inventing remote facts. Git remains the authority for manifests, WebDAV remains the durable blob store, and the local cache remains the only authority for what is already resident.
