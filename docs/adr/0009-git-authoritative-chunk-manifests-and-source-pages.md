# Keep Chunk Manifests and Source Pages as Git-authoritative Markdown/YAML records

Chunk boundaries are evidence addresses, not disposable parser output. Each Readable Raw has a Git-synced Chunk Manifest recording Chunk ids, ordering, heading path, offsets or spans, content hashes, type, and lineage to the Original Raw. Changing segmentation creates a new versioned segmentation record rather than silently rewriting existing Chunk ids.

Each Source is represented by one Markdown Source Page. YAML frontmatter carries the Source manifest metadata; the body carries the human-readable summary, key points, structure, and links. The system does not maintain a second authoritative JSON manifest for the same Source.
