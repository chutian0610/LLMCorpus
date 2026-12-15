# Use fast-forward sync and proposal-based conflict resolution

Knowledge files carry semantic dependencies among Assertion ids, citations, frontmatter, and Chunk Manifests. The synchronizer takes a local application lock, syncs with fast-forward only, backs up divergent work on a branch, and stops on divergence. It does not automatically merge Wiki Pages, Source Pages, or Chunk Manifests. Conflicting files become human-review Change Proposals or are resolved manually before reconciliation.
