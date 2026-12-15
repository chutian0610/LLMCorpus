# Promote one candidate at a time and treat direct edits as proposals

A Candidate Assertion may be promoted only into one Canonical Wiki Page. If no suitable page exists, the promotion proposal may create that page and add its first Assertion in the same atomic change. The same proposal updates the Candidate Assertion's status to `accepted` and records the new `as_` Assertion id. Other pages reference the Assertion through Relationship Records or navigation links rather than copying it.

A Candidate Assertion cannot enter `proposed` while it is marked `suspected_duplicate`. A reviewer must resolve it as `distinct`, `duplicate_of`, or `supersedes` and record the related Candidate or Assertion id. One promotion proposal handles one Candidate Assertion; if multiple candidates need promotion, the UI queues separate proposals. This keeps semantic review, rollback, and commit history explicit.

The daemon watches `wiki/`, `sources/`, `areas/`, and `disputes/` in the Git working tree. After file changes stabilize, it parses the diff. A valid edit becomes a Human Edit Proposal and remains provisional until approval. An invalid edit is copied into Quarantine, the authoritative file is restored from Git, and derived indexes are not updated. This prevents malformed Markdown from silently becoming authoritative knowledge.

By default, local commits are not pushed automatically. The daemon checks the Git remote every 15 minutes with fast-forward-only semantics, while WebDAV uploads attempt soon after Raw capture. Both intervals and manual modes are configurable. The MVP Web/PWA can create Candidate Promotion, Dispute, Relationship, and Area Proposals; it does not include a rich-text Wiki editor, so normal Wiki prose editing remains in Obsidian.
