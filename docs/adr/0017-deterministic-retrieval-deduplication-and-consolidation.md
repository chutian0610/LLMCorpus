# Retrieve, deduplicate, and consolidate without destroying history

Retrieval applies Knowledge Base, sensitivity, and lifecycle filters first, then uses SQLite FTS5 for lexical candidates, then expands through Wiki links, controlled relationships, and Derived Clusters. The final model context is a minimal citation-bearing bundle. Initial retrieval remains local and deterministic; cloud semantic reranking is not part of the first implementation.

Assertion deduplication is conservative. Exact duplication requires the same Source, Chunk, and normalized-text hash. Semantic similarity only creates a suspected-duplicate candidate for human review. Derived Clusters may propose Wiki Page merges, splits, or regroupings, but actual consolidation requires a Change Proposal, preserves aliases to old Page ids, and never deletes a Stable ID.
