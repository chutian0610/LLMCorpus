# Govern direct Markdown edits with proposals and quarantine

A user may edit an authoritative Wiki Page, Source Page, Area Page, or Dispute Page directly in
Obsidian. The daemon watches `wiki/`, `sources/`, `areas/`, and `disputes/` in the Git working
tree and compares every Markdown file with Git HEAD. A file that differs from HEAD is a
provisional edit: it is not authoritative, and it never reaches the derived indexes before a
reviewer approves it.

A valid edit becomes a Human Edit Proposal. The proposal records the before and after content,
the affected object and assertion ids, the validation output, the capture time, and the reason.
Only the proposal file is committed when the edit is captured; the edited file stays provisional
in the working tree until the proposal is approved. Approval revalidates the captured content,
requires the working tree to still hold the captured state and the Git HEAD state to still hold
the captured before-state, writes the file, and creates one commit that contains the file and
the proposal. The derived indexes are updated after that commit, so a crash between the commit
and the index update is repaired by replaying the proposal without a second commit.

An invalid edit enters Quarantine instead of a proposal. The validation rules cover malformed
frontmatter, invalid Markdown layout, duplicate object and assertion ids, broken references to
unknown sources and pages, an invalid lifecycle status, and invalid citations that do not
resolve to a chunk. The user content is copied into the runtime home, separately from the
authoritative repository, together with the validation errors and the recovery guidance. The
authoritative file is restored from Git HEAD and the derived indexes are left untouched, so they
continue to represent Git HEAD. The quarantined copy is the repair material: the user fixes it,
saves it back into the Knowledge Base, and runs another edit scan.

One file has at most one open Human Edit Proposal. A repeated scan of an unchanged working tree
reuses the open proposal instead of drafting a second one, and a newer edit of the same file
marks the earlier proposal obsolete and drafts a new one against the same Git HEAD base. A
rejected proposal reverts the provisional working-tree change instead of silently retaining it,
which keeps the working tree and Git HEAD in agreement.

The proposal target names the object, its type, its title, its file path, and the hash of the
content before the change, so one target shape covers pages, sources, areas, and disputes. The
before and after snapshots are stored in fenced Markdown blocks, because the content of a page
contains its own level two headings and a plain section would cut the snapshot apart.

The API exposes `POST /api/v1/edits/scan`, `GET /api/v1/quarantine`, and
`GET /api/v1/quarantine/{quarantine_id}`, and the review surface shows the quarantined edits
with their validation errors and recovery guidance next to the Human Edit Proposals.

