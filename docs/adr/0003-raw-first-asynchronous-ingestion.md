# Ingest Raw first, deduplicate by hash, then process asynchronously

Initial ingestion only accepts Obsidian Markdown clippings; PDF to Markdown conversion will be added later as an asynchronous preprocessing stage. Every input is persisted as immutable Raw before any LLM summarization. The synchronizer computes its hash, skips exact duplicates, and enqueues accepted Raw for asynchronous ingestion. Ingestion creates a Source summary and candidate Assertions, but does not rewrite the original Raw.
