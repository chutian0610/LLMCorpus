use std::{
    collections::{HashSet, VecDeque},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    chunks::content_hash,
    config::Sensitivity,
    extraction::parse_source_manifest,
    markdown::split_frontmatter,
    proposals::ObjectRecord,
    repo::{ConfigError, other_error},
    runtime::RuntimeStore,
    search::searchable_levels,
    wiki::WikiPageFrontmatter,
};

/// The Stable ID prefix of a Relationship Record.
pub const RELATIONSHIP_ID_PREFIX: &str = "rel_";

/// The controlled relation types between two Wiki Pages.
pub const WIKI_RELATION_TYPES: [&str; 6] = [
    "supports",
    "refines",
    "supersedes",
    "contradicts",
    "depends_on",
    "related_to",
];

/// The controlled relation types between two Sources.
pub const SOURCE_RELATION_TYPES: [&str; 4] =
    ["duplicate_of", "version_of", "translation_of", "supersedes"];

/// The lifecycle vocabulary of a Relationship Record.
pub const RELATIONSHIP_STATUSES: [&str; 4] = ["active", "disputed", "deprecated", "retired"];

/// The endpoint kinds of a Relationship Record.
pub const RELATIONSHIP_KINDS: [&str; 2] = ["wiki", "source"];

/// The relation types a model may propose before the endpoint kinds are known.
pub const PROPOSABLE_RELATION_TYPES: [&str; 9] = [
    "supports",
    "refines",
    "supersedes",
    "contradicts",
    "depends_on",
    "related_to",
    "duplicate_of",
    "version_of",
    "translation_of",
];

/// The lifecycle statuses that the graph returns by default.
pub const DEFAULT_GRAPH_STATUSES: [&str; 2] = ["active", "disputed"];

/// The hard cap of the nodes one graph request may return.
pub const GRAPH_NODE_LIMIT: usize = 300;

/// The default expansion depth of one graph request.
pub const DEFAULT_GRAPH_DEPTH: usize = 1;

/// One governed semantic edge between two knowledge objects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelationshipRecord {
    pub api_version: u32,
    pub relationship_id: String,
    /// The endpoint kind, either `wiki` or `source`.
    pub kind: String,
    pub from_id: String,
    pub to_id: String,
    pub relationship_type: String,
    pub status: String,
    pub evidence_assertion_ids: Vec<String>,
    pub evidence_chunk_ids: Vec<String>,
    pub created_from_candidate_relationship_id: String,
    pub confidence: f64,
    pub source_id: String,
    pub extraction_id: String,
    pub created_at: String,
    pub updated_at: String,
}

impl RelationshipRecord {
    /// The object on the other end of the relationship.
    pub fn other_end(&self, object_id: &str) -> Option<&str> {
        if self.from_id == object_id {
            Some(&self.to_id)
        } else if self.to_id == object_id {
            Some(&self.from_id)
        } else {
            None
        }
    }
}

/// One node of the governed graph.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GraphNode {
    pub object_id: String,
    pub object_type: String,
    pub title: String,
    pub status: String,
    pub sensitivity: Sensitivity,
    pub depth: usize,
}

/// One governed edge of the graph.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GraphEdge {
    pub relationship_id: String,
    pub from_id: String,
    pub to_id: String,
    pub relationship_type: String,
    pub status: String,
    pub evidence_chunk_ids: Vec<String>,
    pub depth: usize,
}

/// One navigation link that is not a semantic edge.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NavigationLink {
    pub from_object_id: String,
    pub to_object_id: String,
    pub to_title: String,
}

/// The bounded graph of one selected object.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GraphView {
    pub root: String,
    pub depth: usize,
    pub node_limit: usize,
    pub capped: bool,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub navigation_links: Vec<NavigationLink>,
    pub diagnostics: Vec<String>,
}

/// The request of one graph expansion.
#[derive(Debug, Clone)]
pub struct GraphRequest {
    pub root: String,
    pub depth: usize,
    pub statuses: Vec<String>,
    pub max_sensitivity: Sensitivity,
    pub node_limit: usize,
}

impl GraphRequest {
    pub fn new(root: impl Into<String>, max_sensitivity: Sensitivity) -> Self {
        Self {
            root: root.into(),
            depth: DEFAULT_GRAPH_DEPTH,
            statuses: Vec::new(),
            max_sensitivity,
            node_limit: GRAPH_NODE_LIMIT,
        }
    }
}

/// Returns the path of one Relationship Record inside the Knowledge Base.
pub fn relationship_path(repository: &Path, relationship_id: &str) -> PathBuf {
    repository
        .join("relationships")
        .join(format!("{relationship_id}.yaml"))
}

/// Reads one Relationship Record.
pub fn parse_relationship(content: &str) -> Result<RelationshipRecord, ConfigError> {
    let record: RelationshipRecord = serde_yaml::from_str(content).map_err(other_error)?;
    validate_relationship(&record).map_err(other_error)?;
    Ok(record)
}

/// Checks that one Relationship Record follows the governed contract.
pub fn validate_relationship(record: &RelationshipRecord) -> Result<(), String> {
    if record.api_version != 1 {
        return Err(format!(
            "the relationship api_version {} is not supported",
            record.api_version
        ));
    }
    if !RELATIONSHIP_KINDS.contains(&record.kind.as_str()) {
        return Err(format!(
            "the relationship kind {} is not one of {}",
            record.kind,
            RELATIONSHIP_KINDS.join(", ")
        ));
    }
    if !RELATIONSHIP_STATUSES.contains(&record.status.as_str()) {
        return Err(format!(
            "the relationship status {} is not one of {}",
            record.status,
            RELATIONSHIP_STATUSES.join(", ")
        ));
    }
    validate_relation_type(&record.kind, &record.relationship_type)
}

/// Renders one Relationship Record as its authoritative YAML file.
pub fn render_relationship(record: &RelationshipRecord) -> Result<String, ConfigError> {
    serde_yaml::to_string(record).map_err(other_error)
}

/// The Relationship Records of the Knowledge Base with the diagnostics of the rejected ones.
#[derive(Debug, Clone, Default)]
pub struct RelationshipDocuments {
    pub records: Vec<RelationshipRecord>,
    pub diagnostics: Vec<String>,
}

/// Lists every Relationship Record of the Knowledge Base in a stable order.
///
/// A record that breaks the governed contract is rejected with a diagnostic instead of
/// failing the whole listing.
pub fn list_relationship_documents(
    repository: &Path,
) -> Result<RelationshipDocuments, ConfigError> {
    let directory = repository.join("relationships");
    if !directory.exists() {
        return Ok(RelationshipDocuments::default());
    }
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(&directory).map_err(other_error)? {
        let path = entry.map_err(other_error)?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "yaml")
        {
            paths.push(path);
        }
    }
    paths.sort();
    let mut documents = RelationshipDocuments::default();
    for path in paths {
        let content = std::fs::read_to_string(&path).map_err(other_error)?;
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        match serde_yaml::from_str::<RelationshipRecord>(&content) {
            Ok(record) => match validate_relationship(&record) {
                Ok(()) => documents.records.push(record),
                Err(reason) => documents.diagnostics.push(format!(
                    "the relationship record {file_name} is rejected: {reason}"
                )),
            },
            Err(error) => documents.diagnostics.push(format!(
                "the relationship record {file_name} cannot be read: {error}"
            )),
        }
    }
    Ok(documents)
}

/// Returns the controlled relation types of two endpoint kinds.
pub fn relation_vocabulary(kind: &str) -> Option<&'static [&'static str]> {
    match kind {
        "wiki" => Some(&WIKI_RELATION_TYPES),
        "source" => Some(&SOURCE_RELATION_TYPES),
        _ => None,
    }
}

/// Checks that one relation type belongs to the vocabulary of its endpoints.
pub fn validate_relation_type(kind: &str, relationship_type: &str) -> Result<(), String> {
    let Some(vocabulary) = relation_vocabulary(kind) else {
        return Err(format!(
            "a relationship of the kind {kind} has no controlled vocabulary"
        ));
    };
    if !vocabulary.contains(&relationship_type) {
        return Err(format!(
            "the relation type {relationship_type} is not in the controlled vocabulary of {kind} \
             relationships: {}",
            vocabulary.join(", ")
        ));
    }
    Ok(())
}

/// Builds the bounded governed graph of one selected object.
pub fn build_graph(
    store: &RuntimeStore,
    repository: &Path,
    request: &GraphRequest,
) -> Result<GraphView, ConfigError> {
    let levels: HashSet<String> = searchable_levels(request.max_sensitivity)
        .into_iter()
        .map(str::to_string)
        .collect();
    let statuses: HashSet<String> = if request.statuses.is_empty() {
        DEFAULT_GRAPH_STATUSES
            .iter()
            .map(|status| status.to_string())
            .collect()
    } else {
        request.statuses.iter().cloned().collect()
    };
    let documents = list_relationship_documents(repository)?;
    let mut diagnostics: Vec<String> = documents.diagnostics;
    let mut nodes: Vec<GraphNode> = Vec::new();
    let mut edges: Vec<GraphEdge> = Vec::new();
    let mut navigation_links: Vec<NavigationLink> = Vec::new();
    let mut capped = false;

    let root = request.root.clone();
    let Some(root_object) = store.get_object(&root)? else {
        diagnostics.push(format!(
            "the object {root} is not part of the derived index"
        ));
        return Ok(GraphView {
            root,
            depth: request.depth,
            node_limit: request.node_limit,
            capped,
            nodes,
            edges,
            navigation_links,
            diagnostics,
        });
    };
    let root_sensitivity = root_object.sensitivity.unwrap_or(Sensitivity::LocalOnly);
    if !levels.contains(root_sensitivity.as_str()) {
        diagnostics.push(format!(
            "the object {root} is {} and the request cannot read that class",
            root_sensitivity.as_str()
        ));
        return Ok(GraphView {
            root,
            depth: request.depth,
            node_limit: request.node_limit,
            capped,
            nodes,
            edges,
            navigation_links,
            diagnostics,
        });
    };

    let mut visited: HashSet<String> = HashSet::new();
    visited.insert(root.clone());
    nodes.push(GraphNode {
        object_id: root.clone(),
        object_type: root_object.object_type.clone(),
        title: root_object.title.clone(),
        status: root_object.status.clone(),
        sensitivity: root_sensitivity,
        depth: 0,
    });

    let relationships = documents.records;
    let mut frontier = VecDeque::from([(root.clone(), 0usize)]);
    while let Some((object_id, depth)) = frontier.pop_front() {
        if depth >= request.depth {
            continue;
        }
        for relationship in &relationships {
            let Some(other) = relationship.other_end(&object_id) else {
                continue;
            };
            if !statuses.contains(&relationship.status) {
                continue;
            }
            if edges
                .iter()
                .any(|edge| edge.relationship_id == relationship.relationship_id)
            {
                continue;
            }
            let Some(other_object) = resolve_node(store, repository, other)? else {
                diagnostics.push(format!(
                    "the relationship {} points at the unknown object {other}",
                    relationship.relationship_id
                ));
                continue;
            };
            let other_sensitivity = other_object.sensitivity.unwrap_or(Sensitivity::LocalOnly);
            if !levels.contains(other_sensitivity.as_str()) {
                continue;
            }
            let known = visited.contains(other);
            if !known && nodes.len() >= request.node_limit {
                capped = true;
                diagnostics.push(format!(
                    "the graph stopped at the node limit of {}",
                    request.node_limit
                ));
                break;
            }
            edges.push(GraphEdge {
                relationship_id: relationship.relationship_id.clone(),
                from_id: relationship.from_id.clone(),
                to_id: relationship.to_id.clone(),
                relationship_type: relationship.relationship_type.clone(),
                status: relationship.status.clone(),
                evidence_chunk_ids: relationship.evidence_chunk_ids.clone(),
                depth: depth + 1,
            });
            if known {
                diagnostics.push(format!(
                    "the relationship {} closes a cycle at {other}",
                    relationship.relationship_id
                ));
                continue;
            }
            visited.insert(other.to_string());
            nodes.push(GraphNode {
                object_id: other.to_string(),
                object_type: other_object.object_type.clone(),
                title: other_object.title.clone(),
                status: other_object.status.clone(),
                sensitivity: other_sensitivity,
                depth: depth + 1,
            });
            frontier.push_back((other.to_string(), depth + 1));
        }
        if capped {
            break;
        }
    }

    for node in &nodes {
        navigation_links.extend(navigation_links_of(repository, node)?);
    }
    navigation_links.sort_by(|left, right| {
        (&left.from_object_id, &left.to_object_id)
            .cmp(&(&right.from_object_id, &right.to_object_id))
    });
    navigation_links.dedup();

    Ok(GraphView {
        root,
        depth: request.depth,
        node_limit: request.node_limit,
        capped,
        nodes,
        edges,
        navigation_links,
        diagnostics,
    })
}

/// Resolves the metadata of one graph node from the derived index or the authoritative file.
fn resolve_node(
    store: &RuntimeStore,
    repository: &Path,
    object_id: &str,
) -> Result<Option<ObjectRecord>, ConfigError> {
    if let Some(object) = store.get_object(object_id)? {
        return Ok(Some(object));
    }
    let wiki_path = repository.join("wiki").join(format!("{object_id}.md"));
    if let Ok(content) = std::fs::read_to_string(&wiki_path)
        && let Ok((frontmatter_text, _)) = split_frontmatter(&content)
        && let Ok(frontmatter) = serde_yaml::from_str::<WikiPageFrontmatter>(frontmatter_text)
    {
        return Ok(Some(ObjectRecord {
            object_id: object_id.to_string(),
            object_type: "wiki_page".to_string(),
            file_path: format!("wiki/{object_id}.md"),
            title: frontmatter.title,
            status: frontmatter.status,
            sensitivity: Some(frontmatter.sensitivity),
            updated_at: frontmatter.updated_at,
            content_hash: content_hash(content.as_bytes()),
        }));
    }
    let source_path = repository.join("sources").join(format!("{object_id}.md"));
    if let Ok(content) = std::fs::read_to_string(&source_path)
        && let Ok(manifest) = parse_source_manifest(&content)
    {
        return Ok(Some(ObjectRecord {
            object_id: object_id.to_string(),
            object_type: "source_page".to_string(),
            file_path: format!("sources/{object_id}.md"),
            title: manifest.source.title,
            status: manifest.source.lifecycle_status,
            sensitivity: Some(manifest.source.sensitivity),
            updated_at: manifest.source.updated_at,
            content_hash: content_hash(content.as_bytes()),
        }));
    }
    Ok(None)
}

/// Returns the navigation links of one Wiki Page.
fn navigation_links_of(
    repository: &Path,
    node: &GraphNode,
) -> Result<Vec<NavigationLink>, ConfigError> {
    if node.object_type != "wiki_page" {
        return Ok(Vec::new());
    }
    let path = repository
        .join("wiki")
        .join(format!("{}.md", node.object_id));
    let Ok(content) = std::fs::read_to_string(&path) else {
        return Ok(Vec::new());
    };
    let mut links = Vec::new();
    for target in wiki_link_targets(&content) {
        let (object_id, title) = match target.split_once('|') {
            Some((id, title)) => (id.trim().to_string(), title.trim().to_string()),
            None => (target.clone(), target.clone()),
        };
        links.push(NavigationLink {
            from_object_id: node.object_id.clone(),
            to_object_id: object_id,
            to_title: title,
        });
    }
    Ok(links)
}

/// Returns every wiki link target of a Markdown body.
pub fn wiki_link_targets(content: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut rest = content;
    while let Some(start) = rest.find("[[") {
        let Some(end) = rest[start + 2..].find("]]") else {
            break;
        };
        let target = rest[start + 2..start + 2 + end].trim().to_string();
        if !target.is_empty() {
            targets.push(target);
        }
        rest = &rest[start + 2 + end + 2..];
    }
    targets
}
