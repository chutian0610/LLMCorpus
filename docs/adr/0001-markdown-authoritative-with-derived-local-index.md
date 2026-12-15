# Markdown is authoritative; SQLite is a derived local index

The system needs Obsidian-compatible Markdown, remote-friendly text synchronization, structured provenance, and deterministic retrieval. We decided that Markdown is the authoritative knowledge store: Wiki Pages contain Assertions as stable block-level Markdown entries. SQLite, vector, graph, and task indexes are local derived caches; they are not synchronized and can be rebuilt from Markdown. This avoids synchronizing binary databases and keeps human knowledge readable and portable.
