# Promote Candidate Relationships into Relationship Records and read a bounded graph

A Candidate Relationship stays on its Source Page until a reviewer promotes it. The proposal
names the candidate relationship, both endpoints, the proposed relation type, the evidence, and
the Relationship Record that the approval will create. The approval revalidates immediately
before it applies: both endpoints must still resolve to known objects, the relation type must
belong to the controlled vocabulary of those endpoints, the evidence must still resolve to its
chunks, and the candidate must still be promotable. A refused approval changes nothing.

The relation type vocabulary depends on the endpoint kinds. A relationship between two Wiki
Pages uses only `supports`, `refines`, `supersedes`, `contradicts`, `depends_on`, and
`related_to`. A relationship between two Sources uses only `duplicate_of`, `version_of`,
`translation_of`, and `supersedes`. A relationship between a Wiki Page and a Source has no
controlled vocabulary and is refused. The extraction model may propose any type of the union,
because it does not know the endpoint kinds; the promotion is the place where the vocabulary is
enforced, so the model output changed with this decision and the prompt template moved to
`source-extraction-v2`.

The approval creates one Relationship Record at `relationships/<relationship_id>.yaml`, moves
the candidate relationship to `accepted` on its Source Page, and updates the proposal. Those
three files are one Git commit, so the governed edge, its lineage, and the review trail never
drift apart. The record follows the contract of the MVP specification: the `api_version`, the
`rel_` Stable ID, the `kind` of the endpoints, the `from_id` and `to_id`, the
`relationship_type`, the `status`, the evidence assertion and chunk ids, the
`created_from_candidate_relationship_id`, and the timestamps. The confidence, the Source id, and
the Extraction Record id are the audit metadata of the promotion.

The graph is derived from the Relationship Records, never from ordinary Wikilinks. A Wikilink
stays a Navigation Link: the graph reports it separately and never turns it into an edge, so
only a Relationship Record carries a relation type, a status, evidence, and a lifecycle. The
graph request names a root object, expands one level by default, and returns the governed
nodes and edges with their Stable IDs and statuses. The lifecycle filter selects the edges, and
the sensitivity filter hides an edge whose endpoint is more sensitive than the request may
read.

The vocabulary is enforced twice. The promotion refuses a candidate whose relation type does not
belong to the vocabulary of its endpoint kinds, and every Relationship Record is validated when
it is read, so a record that was edited into an unknown type never reaches the graph: it is
rejected with a diagnostic and never enters the derived index.

The expansion is bounded. The request stops at the node limit of 300 nodes and reports that it
stopped, both with an explicit flag and with a diagnostic, so a large corpus cannot turn one
graph request into an unbounded walk. The traversal keeps a visited set, so a cycle between two
pages terminates with the two nodes and the two edges. An edge that points at an unknown
object is skipped and reported as a diagnostic instead of failing the whole request, and a
visited node is reported as a cycle. The node limit is checked before an edge is added, so the
graph never returns an edge with an endpoint outside the returned nodes. A request may ask for
at most three levels of expansion; the default stays at one level.

The graph and the relationships are part of the derived index, so a rebuild restores the same
graph from the authoritative records. The graph projection of the derived index is the join of
the object projection, which holds the nodes with their status and sensitivity, and the
relationship projection, which holds the edges with their status; the request filters that join
instead of reading a third copy of the same edges. The runtime schema moved to version 6 for
the relationship projection, and the daemon rebuilds the derived index when it starts, so the
graph is ready without a manual rebuild.

The API exposes `GET /api/v1/candidate-relationships`, `GET /api/v1/relationships`, and
`GET /api/v1/graph`, and the review surface lists the candidate relationships with their
direction, endpoints, evidence, and Source lineage, and renders the bounded graph of a selected
page with Cytoscape.js, as the frontend contract of the specification requires. The governed
edges are also listed as text, so the graph stays readable without a canvas.

