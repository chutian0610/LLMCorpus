# Search by grouped hits and read through citation-aware views

Search exposes `GET /api/v1/search` with a query, result mode, lifecycle filters, Area and Topic filters, source type, date range, pagination, and page size. The default response groups Assertion hits by Wiki Page and includes Stable IDs, titles, snippets, status, Candidate Area or Topic metadata, and Citation Anchor summaries. The server applies sensitivity and lifecycle filters before returning results.

Wiki and Source Pages render from Markdown in the reading view. Assertions show their Citation Anchors; selecting an anchor opens the Chunk summary, a link to Readable Raw, and the Original Raw entry point. If an Original Raw is archived, the UI asks before fetching it rather than automatically downloading a potentially large artifact.
