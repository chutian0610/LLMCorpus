# Preserve conversion lineage, immutable Chunk Sets, and citation integrity

PDF and other binary inputs are converted asynchronously into Readable Raw Markdown. Every conversion records the converter name and version, conversion time, Original Raw hash, Readable Raw hash, and page mapping. Conversion output enters chunking only after minimal quality checks for non-empty text, valid structural elements, and preserved page mapping.

Chunk Manifests are immutable versions identified by `chunk_set_id`. Changing parsers or segmentation algorithms creates a new Chunk Set; existing Chunk ids and Citation Anchors are never rewritten. Before applying a Change Proposal, validators must resolve every active Assertion's Citation Anchor to a valid Chunk, Chunk to Readable Raw, and Readable Raw to Original Raw. They must also enforce sensitivity routing before any model context is assembled.
