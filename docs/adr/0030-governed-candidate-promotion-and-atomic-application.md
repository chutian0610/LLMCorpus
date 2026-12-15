# Apply a Candidate Promotion as one reviewed, revalidated, atomic change

One Change Proposal promotes at most one Candidate Assertion into one Canonical Assertion, either
into an existing Canonical Wiki Page or into a new page created by the same change. The proposal
is drafted with the assertion id, the page id, the evidence chunk ids, and a self-contained
before/after snapshot, so a reviewer can judge the change without reading the whole corpus.

Approval always revalidates immediately before it applies. The revalidation resolves every
evidence chunk, checks that the chunk hashes and the chunk set still match the candidate, refuses
duplicate stable ids and duplicate canonical assertion text, refuses a candidate whose lifecycle
is not promotable, and refuses a target page whose content moved after the proposal was drafted,
because that would make the patch ambiguous. A refused approval changes nothing.

Applying a proposal writes the authoritative Wiki Page, the Source Page candidate transition, and
the proposal record, then creates exactly one Git commit that contains only those paths. The
derived index is updated after the commit and is a projection of the committed Markdown, so a
crash between the commit and the index update is repaired by replaying the proposal: the replay
rebuilds the index from the applied proposal and creates no second commit.

The proposal Markdown stays the authoritative record of the proposal state. A commit cannot
contain its own commit id, so the applied commit id is recorded in the derived index and returned
by the API, while the proposal itself records the base commit and the commit subject. A failed
application leaves Git HEAD untouched and writes an explicit failure state into the proposal file
and the derived index; that failure record stays in the working tree so a reviewer can inspect
it, and it is never silently applied.

Wiki Pages follow the section order of the MVP spec. Each Assertion is a labelled block with an
immutable `^as_` block id and its source, status, and evidence as list items, so the page stays
readable in Obsidian and parseable by the daemon.
