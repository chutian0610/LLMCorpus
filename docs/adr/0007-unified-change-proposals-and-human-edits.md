# Route LLM and human edits through the same proposal path

The knowledge layer needs one auditable write path for model output and human edits. Change Proposals are Git-synced Markdown files with YAML metadata, motivation, affected files, unified diffs, affected Assertion ids, risk level, check status, and approval state. An approved proposal is applied as one atomic Git commit.

Users may edit Wiki Pages directly in Obsidian. When the detector sees a working-tree change, it creates a human-edit Change Proposal, validates Markdown structure, Assertion ids, citations, and frontmatter, and then updates derived indexes and lifecycle state. If validation or review rejects the edit, the provisional working-tree change is reverted rather than silently retained.

New content defaults to `local-only`. The system does not initially use a semantic sensitivity classifier; cloud-capable calls pass through deterministic sensitive-data interception rules for keys, tokens, credentials, private paths, and other configured patterns.
