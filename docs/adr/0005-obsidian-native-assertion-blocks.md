# Represent Assertions with Obsidian-native block IDs

Assertions must remain readable and linkable in Obsidian. We decided to represent each Assertion as a top-level list item under `## Assertions` with an Obsidian block ID such as `^as_2026_000123`, and to store source, status, and validity metadata as nested list items. This gives the parser deterministic anchors without introducing a non-Markdown knowledge file format.
