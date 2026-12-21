use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use crate::{
    config::Sensitivity,
    repo::{ConfigError, other_error},
    runtime::RuntimeStore,
    wiki::WikiPageDocument,
};

/// The lifecycle statuses that local search returns when the request does not narrow them.
pub const DEFAULT_SEARCH_STATUSES: [&str; 2] = ["active", "disputed"];

/// The object types that the local search index knows.
pub const SEARCH_OBJECT_TYPES: [&str; 5] = [
    "wiki_page",
    "assertion",
    "source_page",
    "area_page",
    "dispute_page",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchDocument {
    pub object_id: String,
    pub object_type: String,
    pub title: String,
    pub body: String,
    pub sensitivity: Sensitivity,
    pub lifecycle_status: String,
    pub page_id: Option<String>,
    pub source_id: Option<String>,
    pub area_id: Option<String>,
    pub topics: Vec<String>,
    pub evidence_chunk_ids: Vec<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct SearchQuery {
    pub query: String,
    pub statuses: Vec<String>,
    pub max_sensitivity: Sensitivity,
    pub page_size: usize,
    pub offset: usize,
    pub area_id: Option<String>,
    pub topic: Option<String>,
    pub object_types: Vec<String>,
}

impl SearchQuery {
    pub fn new(query: impl Into<String>, max_sensitivity: Sensitivity) -> Self {
        Self {
            query: query.into(),
            statuses: DEFAULT_SEARCH_STATUSES
                .iter()
                .map(|status| status.to_string())
                .collect(),
            max_sensitivity,
            page_size: 20,
            offset: 0,
            area_id: None,
            topic: None,
            object_types: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub object_id: String,
    pub object_type: String,
    pub assertion_id: Option<String>,
    pub page_id: Option<String>,
    pub title: String,
    pub snippet: String,
    pub score: f64,
    pub lifecycle_status: String,
    pub sensitivity: Sensitivity,
    pub source_id: Option<String>,
    pub evidence_chunk_ids: Vec<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchGroup {
    pub group_id: String,
    pub page_id: Option<String>,
    pub title: String,
    pub lifecycle_status: String,
    pub sensitivity: Sensitivity,
    pub hits: Vec<SearchHit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResults {
    pub query: String,
    pub total: usize,
    pub returned: usize,
    pub groups: Vec<SearchGroup>,
}

/// The sensitivity classes a request may return, from the requested class to the least sensitive.
///
/// The classes are ordered `local-only`, `private`, `public`, where `local-only` is the most
/// sensitive one. A request for `public` therefore returns only public content, and a request
/// for `local-only` returns everything.
pub fn searchable_levels(requested: Sensitivity) -> Vec<&'static str> {
    let rank = requested.rank();
    [
        Sensitivity::LocalOnly,
        Sensitivity::Private,
        Sensitivity::Public,
    ]
    .into_iter()
    .filter(|sensitivity| sensitivity.rank() >= rank)
    .map(|sensitivity| sensitivity.as_str())
    .collect()
}

/// Builds the search documents of one Wiki Page and of the Assertions it holds.
pub fn page_search_documents(document: &WikiPageDocument) -> Vec<SearchDocument> {
    let mut documents = vec![SearchDocument {
        object_id: document.frontmatter.page_id.clone(),
        object_type: "wiki_page".to_string(),
        title: document.frontmatter.title.clone(),
        body: document.summary.clone(),
        sensitivity: document.frontmatter.sensitivity,
        lifecycle_status: document.frontmatter.status.clone(),
        page_id: Some(document.frontmatter.page_id.clone()),
        source_id: None,
        area_id: document.frontmatter.primary_area.clone(),
        topics: document.frontmatter.topics.clone(),
        evidence_chunk_ids: Vec::new(),
        updated_at: document.frontmatter.updated_at.clone(),
    }];
    for assertion in &document.assertions {
        documents.push(SearchDocument {
            object_id: assertion.assertion_id.clone(),
            object_type: "assertion".to_string(),
            title: assertion.label.clone(),
            body: assertion.text.clone(),
            sensitivity: document.frontmatter.sensitivity,
            lifecycle_status: effective_lifecycle(&assertion.status, &document.frontmatter.status),
            page_id: Some(document.frontmatter.page_id.clone()),
            source_id: assertion.source_id.clone(),
            area_id: document.frontmatter.primary_area.clone(),
            topics: document.frontmatter.topics.clone(),
            evidence_chunk_ids: assertion.evidence_chunk_ids.clone(),
            updated_at: document.frontmatter.updated_at.clone(),
        });
    }
    documents
}

/// An Assertion is only searchable when both it and its Canonical Wiki Page are.
pub fn effective_lifecycle(assertion_status: &str, page_status: &str) -> String {
    if assertion_status == "active" {
        page_status.to_string()
    } else {
        assertion_status.to_string()
    }
}

/// Turns a user query into an FTS5 match expression that cannot reach outside the index.
pub fn to_match_expression(query: &str) -> Option<String> {
    const MAX_QUERY_CHARS: usize = 2048;
    if query.chars().count() > MAX_QUERY_CHARS {
        return None;
    }
    let terms = query
        .split(|character: char| !character.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .map(|term| format!("\"{}\"", term.replace('"', "")))
        .collect::<Vec<_>>();
    if terms.is_empty() {
        return None;
    }
    Some(terms.join(" AND "))
}

/// The lifecycle and sensitivity filters of one search request.
pub struct SearchFilters {
    pub levels: Vec<String>,
    pub statuses: Vec<String>,
    pub types: Vec<String>,
    pub area_id: Option<String>,
    pub topic: Option<String>,
    topic_pattern: Option<String>,
}

impl SearchFilters {
    pub fn new(query: &SearchQuery) -> Self {
        let levels = searchable_levels(query.max_sensitivity)
            .into_iter()
            .map(str::to_string)
            .collect();
        let statuses = if query.statuses.is_empty() {
            DEFAULT_SEARCH_STATUSES
                .iter()
                .map(|status| status.to_string())
                .collect()
        } else {
            query.statuses.clone()
        };
        let types = if query.object_types.is_empty() {
            SEARCH_OBJECT_TYPES
                .iter()
                .map(|object_type| object_type.to_string())
                .collect()
        } else {
            query.object_types.clone()
        };
        Self {
            levels,
            statuses,
            types,
            area_id: query.area_id.clone(),
            topic_pattern: query.topic.as_ref().map(|topic| format!("%\"{topic}\"%")),
            topic: query.topic.clone(),
        }
    }

    fn where_clause(&self) -> String {
        let marks = |values: &[String], start: usize| {
            (0..values.len())
                .map(|index| format!("?{}", start + index))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let levels_marks = marks(&self.levels, 2);
        let statuses_marks = marks(&self.statuses, 2 + self.levels.len());
        let types_marks = marks(&self.types, 2 + self.levels.len() + self.statuses.len());
        let area_clause = if self.area_id.is_some() {
            " AND d.area_id = ?"
        } else {
            ""
        };
        let topic_clause = if self.topic.is_some() {
            " AND d.topics_json LIKE ?"
        } else {
            ""
        };
        format!(
            "d.sensitivity IN ({levels_marks}) AND d.lifecycle_status IN ({statuses_marks}) AND d.object_type IN ({types_marks}){area_clause}{topic_clause}"
        )
    }

    fn arguments(&self) -> Vec<&dyn rusqlite::ToSql> {
        let mut arguments: Vec<&dyn rusqlite::ToSql> = Vec::new();
        for level in &self.levels {
            arguments.push(level);
        }
        for status in &self.statuses {
            arguments.push(status);
        }
        for object_type in &self.types {
            arguments.push(object_type);
        }
        if let Some(area_id) = &self.area_id {
            arguments.push(area_id);
        }
        if let Some(pattern) = &self.topic_pattern {
            arguments.push(pattern);
        }
        arguments
    }
}

impl RuntimeStore {
    /// Adds or replaces one document in the local search index.
    pub fn upsert_search_document(&self, document: &SearchDocument) -> Result<(), ConfigError> {
        self.upsert_search_documents(std::slice::from_ref(document))
    }

    /// Adds or replaces several documents in one transaction.
    pub fn upsert_search_documents(&self, documents: &[SearchDocument]) -> Result<(), ConfigError> {
        let mut connection = self.connection.lock().map_err(|_| lock_error())?;
        let transaction = connection.transaction().map_err(other_error)?;
        for document in documents {
            transaction
                .execute(
                    "DELETE FROM search_fts WHERE object_id = ?1",
                    [&document.object_id],
                )
                .map_err(other_error)?;
            transaction
                .execute(
                    "INSERT INTO search_fts (object_id, object_type, title, body) VALUES (?1, ?2, ?3, ?4)",
                    rusqlite::params![
                        document.object_id,
                        document.object_type,
                        document.title,
                        document.body
                    ],
                )
                .map_err(other_error)?;
            transaction
                .execute(
                    "INSERT INTO search_documents (object_id, object_type, title, sensitivity, lifecycle_status, page_id, source_id, area_id, topics_json, evidence_chunk_ids_json, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(object_id) DO UPDATE SET
                   object_type = excluded.object_type,
                   title = excluded.title,
                   sensitivity = excluded.sensitivity,
                   lifecycle_status = excluded.lifecycle_status,
                   page_id = excluded.page_id,
                   source_id = excluded.source_id,
                   area_id = excluded.area_id,
                   topics_json = excluded.topics_json,
                   evidence_chunk_ids_json = excluded.evidence_chunk_ids_json,
                   updated_at = excluded.updated_at",
                    rusqlite::params![
                        document.object_id,
                        document.object_type,
                        document.title,
                        document.sensitivity.as_str(),
                        document.lifecycle_status,
                        document.page_id,
                        document.source_id,
                        document.area_id,
                        serde_json::to_string(&document.topics).map_err(other_error)?,
                        serde_json::to_string(&document.evidence_chunk_ids).map_err(other_error)?,
                        document.updated_at
                    ],
                )
                .map_err(other_error)?;
        }
        transaction.commit().map_err(other_error)
    }

    /// Removes one document from the local search index.
    pub fn remove_search_document(&self, object_id: &str) -> Result<(), ConfigError> {
        let mut connection = self.connection.lock().map_err(|_| lock_error())?;
        let transaction = connection.transaction().map_err(other_error)?;
        transaction
            .execute("DELETE FROM search_fts WHERE object_id = ?1", [object_id])
            .map_err(other_error)?;
        transaction
            .execute(
                "DELETE FROM search_documents WHERE object_id = ?1",
                [object_id],
            )
            .map_err(other_error)?;
        transaction.commit().map_err(other_error)
    }

    /// Removes every document from the local search index.
    pub fn clear_search_index(&self) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute_batch("DELETE FROM search_fts; DELETE FROM search_documents;")
            .map_err(other_error)?;
        Ok(())
    }

    /// Counts the indexed documents.
    pub fn search_document_count(&self) -> Result<usize, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row("SELECT COUNT(*) FROM search_documents", [], |row| {
                row.get::<_, i64>(0)
            })
            .map(|count| count.max(0) as usize)
            .map_err(other_error)
    }

    /// Reads one indexed document with its metadata.
    pub fn get_search_document(
        &self,
        object_id: &str,
    ) -> Result<Option<SearchDocument>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row(
                "SELECT d.object_id, d.object_type, d.title, d.sensitivity, d.lifecycle_status, d.page_id, d.source_id, d.area_id, d.topics_json, d.evidence_chunk_ids_json, d.updated_at, f.body
                 FROM search_documents d LEFT JOIN search_fts f ON f.object_id = d.object_id
                 WHERE d.object_id = ?1",
                [object_id],
                |row| {
                    let topics: String = row.get(8)?;
                    let evidence_chunk_ids: String = row.get(9)?;
                    Ok(SearchDocument {
                        object_id: row.get(0)?,
                        object_type: row.get(1)?,
                        title: row.get(2)?,
                        body: row.get::<_, Option<String>>(11)?.unwrap_or_default(),
                        sensitivity: parse_sensitivity(&row.get::<_, String>(3)?),
                        lifecycle_status: row.get(4)?,
                        page_id: row.get(5)?,
                        source_id: row.get(6)?,
                        area_id: row.get(7)?,
                        topics: serde_json::from_str(&topics).unwrap_or_default(),
                        evidence_chunk_ids: serde_json::from_str(&evidence_chunk_ids)
                            .unwrap_or_default(),
                        updated_at: row.get(10)?,
                    })
                },
            )
            .optional()
            .map_err(other_error)
    }

    /// Runs a filtered full-text query and groups the hits by their Canonical Wiki Page.
    pub fn search(&self, query: &SearchQuery) -> Result<SearchResults, ConfigError> {
        let Some(expression) = to_match_expression(&query.query) else {
            return Ok(SearchResults {
                query: query.query.clone(),
                total: 0,
                returned: 0,
                groups: Vec::new(),
            });
        };
        let filters = SearchFilters::new(query);
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let statement = format!(
            "SELECT d.object_id, d.object_type, d.title, d.sensitivity, d.lifecycle_status, d.page_id, d.source_id, d.evidence_chunk_ids_json, d.updated_at,
                    snippet(search_fts, -1, '[', ']', '…', 12) AS snippet,
                    bm25(search_fts) AS score
             FROM search_fts
             JOIN search_documents d ON d.object_id = search_fts.object_id
             WHERE search_fts MATCH ?1 AND {filters}
             ORDER BY score
             LIMIT {limit} OFFSET {offset}",
            filters = filters.where_clause(),
            limit = query.page_size.max(1),
            offset = query.offset,
        );
        let mut arguments: Vec<&dyn rusqlite::ToSql> = vec![&expression];
        arguments.extend(filters.arguments());
        let mut hits = Vec::new();
        {
            let mut prepared = connection.prepare(&statement).map_err(other_error)?;
            let rows = prepared
                .query_map(arguments.as_slice(), |row| {
                    let evidence_chunk_ids: String = row.get(7)?;
                    Ok(SearchHit {
                        object_id: row.get(0)?,
                        object_type: row.get(1)?,
                        assertion_id: None,
                        page_id: row.get(5)?,
                        title: row.get(2)?,
                        snippet: row.get(9)?,
                        score: row.get(10)?,
                        lifecycle_status: row.get(4)?,
                        sensitivity: parse_sensitivity(&row.get::<_, String>(3)?),
                        source_id: row.get(6)?,
                        evidence_chunk_ids: serde_json::from_str(&evidence_chunk_ids)
                            .unwrap_or_default(),
                        updated_at: row.get(8)?,
                    })
                })
                .map_err(other_error)?;
            for row in rows {
                hits.push(row.map_err(other_error)?);
            }
        }
        let count_statement = format!(
            "SELECT COUNT(*) FROM search_fts JOIN search_documents d ON d.object_id = search_fts.object_id WHERE search_fts MATCH ?1 AND {filters}",
            filters = filters.where_clause(),
        );
        let mut count_arguments: Vec<&dyn rusqlite::ToSql> = vec![&expression];
        count_arguments.extend(filters.arguments());
        let total = connection
            .query_row(&count_statement, count_arguments.as_slice(), |row| {
                row.get::<_, i64>(0)
            })
            .map(|count| count.max(0) as usize)
            .map_err(other_error)?;
        drop(connection);
        Ok(self.group_hits(hits, total, query))
    }

    fn group_hits(&self, hits: Vec<SearchHit>, total: usize, query: &SearchQuery) -> SearchResults {
        let mut groups: Vec<SearchGroup> = Vec::new();
        for mut hit in hits {
            if hit.object_type == "assertion" {
                hit.assertion_id = Some(hit.object_id.clone());
            }
            let group_id = match (&hit.page_id, hit.object_type.as_str()) {
                (Some(page_id), "assertion") => page_id.clone(),
                _ => hit.object_id.clone(),
            };
            if let Some(group) = groups.iter_mut().find(|group| group.group_id == group_id) {
                group.hits.push(hit);
                continue;
            }
            let page = match &hit.page_id {
                Some(page_id) if hit.object_type == "assertion" => {
                    self.get_search_document(page_id).ok().flatten()
                }
                _ => None,
            };
            groups.push(SearchGroup {
                group_id,
                page_id: hit.page_id.clone(),
                title: page
                    .as_ref()
                    .map(|document| document.title.clone())
                    .unwrap_or_else(|| hit.title.clone()),
                lifecycle_status: page
                    .as_ref()
                    .map(|document| document.lifecycle_status.clone())
                    .unwrap_or_else(|| hit.lifecycle_status.clone()),
                sensitivity: page
                    .as_ref()
                    .map(|document| document.sensitivity)
                    .unwrap_or(hit.sensitivity),
                hits: vec![hit],
            });
        }
        SearchResults {
            query: query.query.clone(),
            total,
            returned: groups.iter().map(|group| group.hits.len()).sum(),
            groups,
        }
    }
}

fn parse_sensitivity(value: &str) -> Sensitivity {
    Sensitivity::parse(value).unwrap_or(Sensitivity::LocalOnly)
}

fn lock_error() -> ConfigError {
    ConfigError::Invalid("runtime index lock is unavailable".into())
}
