# LLMCorpus

LLMCorpus is a personal corpus system that turns immutable evidence into auditable knowledge. It is not a general note editor or chat memory.

## Evidence

**Source**:
A summary-level record derived from one **Raw** during ingestion; it provides the stable entry point for later **Assertions**.
_Avoid_: raw file, source file

**Raw**:
An immutable captured input artifact, such as an Obsidian clipping, PDF, webpage snapshot, chat record, or code note.
_Avoid_: source, document

**Original Raw**:
The first immutable captured artifact for an ingestion event, such as a PDF or Markdown clipping; derived representations never replace it.
_Avoid_: uploaded file, backup

**Raw Manifest**:
A versioned pointer record that identifies a **Raw** by stable id, content hash, origin, size, and capture time; it is not the Raw itself.
_Avoid_: raw file, ingestion state

**Readable Raw**:
An immutable Markdown representation derived from a **Raw** for reading, chunking, and citation.
_Avoid_: cleaned file, extracted text

**Chunk**:
A stable semantic segment of a **Readable Raw** that can be cited as evidence.
_Avoid_: paragraph, snippet

**Chunk Manifest**:
A versioned segmentation record that identifies the stable **Chunks** derived from a **Readable Raw** and preserves their offsets, hashes, headings, and lineage.
_Avoid_: index file, chunk cache

**Chunk Set**:
An immutable version of the Chunk Manifest produced by one segmentation run.
_Avoid_: chunk cache, reindex

**Retrieval Bundle**:
The filtered, citation-bearing context assembled for a model request.
_Avoid_: prompt, search result

**Query Session**:
A bounded multi-turn interaction whose turns are answered against retrieved knowledge without mutating it.
_Avoid_: chat, conversation

**Governed Query Agent**:
The bounded reasoning loop that selects authorized read-only tools to answer a query; it cannot mutate the authoritative knowledge layer.
_Avoid_: autonomous agent, chatbot

**Tool Registry**:
The configured set of tools available to a **Governed Query Agent**, including each tool's capability, authorization mode, and limits.
_Avoid_: plugin market, command list

**Tool Grant**:
A user or configuration decision that permits a specific tool to read a specific URL, file, directory, upload, or capability scope.
_Avoid_: permission, login

**Tool Invocation Record**:
The auditable record of one agent tool call, including tool id, grant, arguments summary, result hash, duration, and error state.
_Avoid_: debug log, trace

**External Fetch Raw**:
An immutable captured artifact produced by an authorized web fetch, with URL, fetch time, content hash, metadata, and extracted text.
_Avoid_: web cache, screenshot

**Local File Raw**:
An immutable captured artifact produced by reading an explicitly granted local file, with path scope, content hash, metadata, and extracted text.
_Avoid_: direct file access, local cache

**Interaction Raw**:
An immutable captured record of a Query Session turn, user feedback, answer references, and feedback context.
_Avoid_: chat log, transcript

**Feedback Extraction**:
The governed extraction of candidate corrections, claims, relationships, or page changes from an **Interaction Raw**.
_Avoid_: chat learning, auto-update

**Feedback Action**:
The controlled intent of user feedback: correction, contradiction, new claim, new page candidate, merge or split candidate, or scope issue.
_Avoid_: suggestion, comment

**Stable ID**:
A permanent typed identifier for a Source, Raw, Chunk, Assertion, or Change Proposal; it is never reused or renumbered.
_Avoid_: file name, row number

**Source Page**:
A Markdown record containing the manifest metadata and human-readable summary for one **Source**.
_Avoid_: source manifest file, metadata JSON

**Citation Anchor**:
A structured pointer from a claim to the **Chunk** that supports it.
_Avoid_: link, reference

**Search Hit**:
One matching **Assertion** or governed object that a local search returns, with its snippet, score, lifecycle, sensitivity, and **Citation Anchor** summary.
_Avoid_: result row, document match

**Citation Lineage**:
The reverse path from an **Assertion** through its **Chunk** and **Chunk Set** to the **Readable Raw** and the **Original Raw** manifest.
_Avoid_: source trail, breadcrumb

## Knowledge

**Assertion**:
A discrete claim in the knowledge layer that either cites a **Citation Anchor** or is explicitly marked as a **Hypothesis**.
_Avoid_: fact, point

**Candidate Assertion**:
An Assertion-like extraction produced during ingestion, stored with its **Source** until a Change Proposal moves it into a Wiki Page.
_Avoid_: draft fact, suggestion

**Candidate Relationship**:
A model-proposed typed semantic edge between two Wiki Pages or two Sources, stored with its **Source** until a Change Proposal creates a Relationship Record.
_Avoid_: suggested link, auto edge

**Lifecycle Status**:
The controlled current state of a durable knowledge object, such as active, disputed, deprecated, or retired.
_Avoid_: visibility, health

**Extraction Record**:
The auditable record of one model extraction run, including model metadata, prompt template identity, input/output hashes, usage, and result state.
_Avoid_: prompt log, model cache
**Hypothesis**:
A low-confidence or unsupported **Assertion** that is not eligible for stable knowledge status.
_Avoid_: guess, draft

**Wiki Page**:
A curated document that organizes related **Assertions** about one bounded topic.
_Avoid_: note, article

**Canonical Wiki Page**:
The single Wiki Page where an **Assertion** is authored; related pages reference it instead of copying it.
_Avoid_: duplicate page, mirror page

**Candidate Promotion**:
The governed change that moves one **Candidate Assertion** into an **Assertion** on its **Canonical Wiki Page**.
_Avoid_: approval, auto-write

**Canonical Assertion**:
The one promoted **Assertion** that a **Candidate Assertion** becomes after an approved **Candidate Promotion**; it lives on exactly one **Canonical Wiki Page** and keeps the candidate id as its lineage.
_Avoid_: final fact, promoted note

**Knowledge Base**:
The whole governed corpus of Sources, Wiki Pages, Assertions, indexes, and archives managed as one system.
_Avoid_: vault, workspace

**Area**:
A human-confirmed, evolving topical subdivision of the **Knowledge Base**; it classifies and scopes knowledge but does not define a storage or security boundary.
_Avoid_: folder, category

**Candidate Area**:
A proposed topical grouping that has not been confirmed as an **Area**.
_Avoid_: folder, tag

**Area Page**:
The canonical Markdown record that defines one **Area**, its status, aliases, inclusion criteria, and lifecycle history.
_Avoid_: folder, category page

**Derived Cluster**:
A read-only grouping inferred from links, shared Sources, co-occurrence, or embedding similarity; it is not a manually maintained taxonomy.
_Avoid_: folder, category

**Topic**:
A cross-cutting descriptive label that can overlap with any **Area**.
_Avoid_: category, folder

## Change Control

**Change Proposal**:
A reviewable, atomic proposed modification to existing knowledge.
_Avoid_: edit, patch

**Human Edit Proposal**:
A **Change Proposal** generated from a user's direct Markdown edit after working-tree validation.
_Avoid_: manual commit, direct write

**Quarantine**:
The holding state for an invalid working-tree edit; it preserves the user input for repair without updating derived indexes or authoritative state.
_Avoid_: deletion, rejection

**Dispute**:
An explicit relationship between conflicting **Assertions** that preserves their disagreement until a human resolves it.
_Avoid_: conflict, contradiction

**Dispute Page**:
The canonical Markdown record for a **Dispute**, including conflicting Assertions, evidence, temporal scope, and resolution state.
_Avoid_: conflict note, contradiction file

**Relationship Vocabulary**:
The controlled set of named relationships allowed between knowledge objects.
_Avoid_: free-form tags, ad hoc labels

**Relationship Record**:
The canonical governance record for a typed semantic edge between knowledge objects, including Stable ID, direction, status, evidence, and timestamps.
_Avoid_: wikilink, backlink

**Navigation Link**:
A Markdown link used for reading and traversal; it does not assert a governed semantic relationship.
_Avoid_: relationship, evidence link

**Governed Graph**:
The bounded view of **Relationship Records** around one selected object; it exposes typed semantic edges with their status and evidence, never ordinary **Navigation Links**.
_Avoid_: link graph, mind map

**Resolution Outcome**:
The controlled result of a resolved **Dispute**: one side affirmed, one side rejected, a synthesis created, a temporal distinction recorded, or the conflict made obsolete.
_Avoid_: winner, decision

**Source Relationship**:
A directed relationship between **Sources** that records duplication, versioning, translation, or supersession; it is a **Relationship Record** whose endpoints are Sources.
_Avoid_: duplicate link

**Decay**:
The governed reduction of confidence, priority, or active status for low-value derived knowledge; it does not archive or delete a **Wiki Page**.
_Avoid_: forgetting, cleanup

**Pinned Raw**:
A **Raw** whose user explicitly intends its original artifact to remain resident; in the MVP it uses the same default residency policy as an **Active Raw**.
_Avoid_: favorite, bookmark

**Archived Raw**:
An **Archived Raw** is a **Raw** whose original artifact is retained in the archive but omitted from the working device by default; its **Source** remains fully available.
_Avoid_: deleted source, cold file

**Raw Residency Lifecycle**:
The controlled placement states of a **Raw** original artifact: **Active Raw**, **Pinned Raw**, or **Archived Raw**; it governs artifact placement and does not change knowledge **Lifecycle Status**.
_Avoid_: deletion, knowledge lifecycle

**Active Raw**:
A **Raw** whose original artifact is eligible for default residency on a working device.
_Avoid_: open file, current file

**Device Residency**:
The per-working-device presence of a **Raw** original artifact, independent of the portable **Raw Manifest**.
_Avoid_: global status, ownership

**Device Identity**:
The stable, non-synchronized `device_<ULID>` identity of a working copy's runtime home; it scopes automatic **Restore Intent** execution.
_Avoid_: daemon identity, machine owner

**Restore Intent**:
A portable request in a **Raw Manifest** for the requesting **Device Identity** to return an **Archived Raw** to `active` or `pinned`.
_Avoid_: download command, adoption

## Access

**Sensitivity**:
The access classification that controls where content may be processed; it is one of `local-only`, `private`, or `public`.
_Avoid_: visibility, privacy level
