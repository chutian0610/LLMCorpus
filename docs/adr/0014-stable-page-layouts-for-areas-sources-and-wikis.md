# Use stable page layouts for Areas, Sources, and Wiki Pages

Areas, Sources, and Wiki Pages are durable Markdown records, so their paths and required sections must remain predictable. Area Pages live at `areas/<area_id>.md`, Source Pages at `sources/<source_id>.md`, and Wiki Pages at `wiki/<page_id>.md`. Paths never encode mutable classification; frontmatter carries Area, Candidate Area, Topic, status, and sensitivity metadata.

Area Pages define purpose, inclusion criteria, aliases, related Areas, and lifecycle history. Source Pages contain Summary, Key Points, Structure, Candidate Assertions, Candidate Relationships, and Related Wiki Pages. Wiki Pages contain Summary, Assertions, Relationships, Disputes, and Sources. Parsers validate these layouts before updating derived indexes.
