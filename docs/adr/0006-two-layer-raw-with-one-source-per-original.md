# Use original and readable Raws with one Source per original

Large binary evidence needs a faithful original and a machine-readable representation. We decided to preserve PDFs and other original artifacts as immutable Original Raws, while asynchronous conversion creates immutable Readable Raw Markdown for chunking and citations. Assertions cite Chunks in Readable Raw, and Citation Anchors preserve a lineage back to the Original Raw.

Each Original Raw produces at most one Source in the current Knowledge Base, even when it is a long book or PDF; chapters and sections are represented by Chunks or other structured segments rather than additional Sources. A Raw hash is globally deduplicated. If the same evidence is encountered again, the synchronizer creates a Source Relationship and skips repeated ingestion; cross-domain relevance is represented by Area, Topic, and graph links rather than duplicating the Source.
