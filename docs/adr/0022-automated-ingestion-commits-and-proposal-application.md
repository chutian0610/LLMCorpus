# Automatically commit validated ingestion output, but apply Wiki changes only through Proposals

Validated ingestion may automatically create and atomically commit a Source Page, its Chunk Set, and its Extraction Record. These records represent evidence processing and Candidate Assertions; they do not modify the authoritative Wiki knowledge layer. Moving a Candidate Assertion into a Wiki Page, changing an existing Assertion, or regrouping pages requires a Change Proposal.

Change Proposals live at `proposals/<proposal_id>.md`. Their YAML metadata includes proposal id, title, status, risk, author, timestamps, approver, applied commit, affected ids, and check results; the body contains motivation, unified diff, and review notes. The Web UI may approve or reject only proposals whose hard checks pass. Approval triggers a fresh server-side validation and one atomic Git commit. Rejection preserves the proposal and diff for audit but does not modify authoritative pages.
