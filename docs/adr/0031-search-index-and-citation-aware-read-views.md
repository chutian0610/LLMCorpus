# Search with a rebuildable FTS index and read through citation lineage

Local retrieval uses one SQLite FTS5 index over the Source, Wiki, Assertion, Area, and Dispute
text. The index is derived: `rebuild-index` reconstructs the object, assertion, candidate, and
search projections from the Git-authoritative Markdown, so deleting the SQLite file and rebuilding
it restores the same search results and the same object lookups.

The lifecycle and sensitivity filters run in the SQL query, before the results are assembled. The
default lifecycle set is `active` and `disputed`, so draft, retired, deprecated, candidate, and
hypothesis content stays out of the default search. The sensitivity ceiling is configured once as
`sensitivity.max_searchable` and a request may only lower it. An Assertion is only searchable when
its own lifecycle and the lifecycle of its Canonical Wiki Page both allow it, so a draft page does
not leak through the Assertions it holds.

Search returns Assertion hits grouped by their Canonical Wiki Page. Every hit carries the Stable
ID, the title, the FTS snippet, the BM25 score, the lifecycle, the sensitivity, and the evidence
chunk ids that anchor it. The query is turned into an explicit AND of quoted terms, so a user
query can never reach outside the index.

Read views render from the authoritative Markdown. A Wiki Page view carries its summary, its
Assertions, and its Source links; an Assertion view carries its Citation Anchors and the reverse
lineage from the Assertion through its Chunk and its Chunk Set to the Readable Raw and the Original
Raw manifest; a Chunk view carries the same lineage; a Source view carries its candidates, its
chunks, and its metadata. One Assertion resolves to exactly one Canonical Wiki Page, and no read
view copies the canonical text of another page.

The search index follows the authoritative files: a promoted Assertion updates the page and
assertion documents in the same transaction that updates the derived index, and a full rebuild
restores the same documents from the Markdown.
