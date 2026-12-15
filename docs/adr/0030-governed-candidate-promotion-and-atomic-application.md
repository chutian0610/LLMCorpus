# Apply a Candidate Promotion as one reviewed, revalidated, atomic change

One Change Proposal promotes at most one Candidate Assertion into one Canonical Assertion, either
into an existing Canonical Wiki Page or into a new page created by the same change. The proposal
is drafted with the assertion id, the page id, the evidence chunk ids, and a self-contained
before/after snapshot, so a reviewer can judge the change without reading the whole corpus. The
proposal frontmatter carries the id, title, kind, status, author, risk, timestamps, approver,
affected ids, evidence chunk ids, validation hash, and check results.

Approval always revalidates immediately before it applies. The revalidation resolves every
evidence chunk, checks that the chunk hashes and the chunk set still match the candidate, refuses
duplicate stable ids and duplicate canonical assertion text, refuses a candidate whose lifecycle
is not promotable, and refuses a target page whose content moved after the proposal was drafted,
because that would make the patch ambiguous. A refused approval changes nothing.

Only the target Wiki Page carries an ambiguous patch, because the promotion writes that page as a
whole snapshot. The Source Page change is a candidate status transition that is recomputed on the
current Source Page, so promoting a second Candidate Assertion from the same Source stays
possible; the reviewer only has to draft that second proposal against the current page state.
A canonical assertion is never copied into another page, so the revalidation also refuses a
candidate whose text already is a canonical assertion somewhere else.

Applying a proposal writes the authoritative Wiki Page, the Source Page candidate transition, and
the proposal record, then creates exactly one Git commit that contains only those paths. The
commit message records the proposal id and the approver, so the review trail stays in the Git
history. The derived index is updated after the commit and is a projection of the committed
Markdown, so a crash between the commit and the index update is repaired by replaying the
proposal: the replay rebuilds the index from the applied proposal and creates no second commit.

The proposal Markdown stays the authoritative record of the proposal state. A commit cannot
contain its own commit id, so the applied commit id is recorded in the derived index and returned
by the API, while the proposal itself records the commit subject. This is the one place where
ADR-0022 asks for a field that a record cannot hold about itself.

A failed application leaves Git HEAD untouched and writes an explicit failure state into the
proposal file and the derived index; that failure record stays in the working tree so a reviewer
can inspect it, and it is never silently applied. A proposal whose target page drifted can never
be applied as drafted, so it becomes `obsolete`; a proposal whose evidence or lifecycle is wrong
becomes `failed` and can be reviewed and applied again once the problem is fixed.

Drafting a proposal writes the proposal record and commits it on its own, so the proposal history
shows when a change was proposed and when it was applied. The proposal endpoints
`POST /api/v1/proposals` and `GET /api/v1/assertions` extend the MVP endpoint table: the first is
required by ADR-0026, which lets the Web UI create Candidate Promotion proposals, and the second
lets the review surface show the canonical assertions that a promotion produced.

Wiki Pages follow the section order of the MVP spec and ADR-0014: Summary, Assertions,
Relationships, Disputes, and Sources. Each Assertion is a labelled block with an immutable `^as_`
block id and its source, status, and evidence as list items, so the page stays readable in
Obsidian and parseable by the daemon. This follows the block layout that the MVP spec fixes in
section 4.6 rather than the top-level list item of ADR-0005, and it keeps the metadata of
ADR-0005 as nested list items; the spec and ADR-0008 already replaced the assertion id format of
ADR-0005, so the block layout follows the newer contract.
