import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import cytoscape from "cytoscape";
import { FormEvent, useEffect, useRef, useState } from "react";

import {
  SetupOutcome,
  SetupStatus,
  SetupWizard,
} from "./setupWizard";

import "./styles.css";

const TOKEN_STORAGE_KEY = "llmcorpus.token";

function readStoredToken(): string {
  try {
    return window.localStorage.getItem(TOKEN_STORAGE_KEY) ?? "";
  } catch {
    return "";
  }
}

function storeToken(value: string) {
  try {
    window.localStorage.setItem(TOKEN_STORAGE_KEY, value);
  } catch {
    // A browser without local storage still works for this session.
  }
}

type Status = {
  schema_version: number;
  daemon_id: string;
  runtime_home: string;
  index_ready: boolean;
};

type RawRecord = {
  raw_id: string;
  original_filename: string;
  content_sha256: string;
  upload_state: string;
  lifecycle: string;
  deduplication_state: string;
  residency?: RawResidency;
};

type RawResidency = {
  raw_id: string;
  local_resident: boolean | null;
  remote_available: boolean | null;
  restore_requested: string | null;
  device_id: string;
  sync_state: string;
  last_sync_error: string | null;
};

type SyncStatus = {
  state: string;
  local_head: string | null;
  remote_head: string | null;
  ahead_count: number;
  behind_count: number;
  divergent_paths: string[];
  backup_branch: string | null;
  last_error: string | null;
};

type ChunkRecord = {
  chunk_id: string;
  chunk_set_id: string;
  original_raw_id: string;
  readable_raw_id: string;
  ordinal: number;
  heading_path: string[];
  byte_start: number;
  byte_end: number;
  content_sha256: string;
  text: string;
};

type TaskRecord = {
  task_key: string;
  related_raw_id: string;
  state: string;
  attempt_count: number;
  last_error: string | null;
};

type CitationReference = {
  chunk_set_id: string;
  chunk_id: string;
  content_sha256: string;
};

type CandidateAssertion = {
  candidate_id: string;
  text: string;
  confidence: number;
  classification: string;
  citations: CitationReference[];
  extraction_record_id: string;
  lifecycle_status: string;
};

type CandidateRelationshipSummary = {
  candidate_relationship_id: string;
  from_page_id: string | null;
  to_page_id: string | null;
  from_page_title: string;
  to_page_title: string;
  relation_type: string;
  confidence: number;
  citations: CitationAnchor[];
  extraction_record_id: string;
  lifecycle_status: string;
  promoted_relationship_id: string | null;
  source_id: string;
};

type GraphNode = {
  object_id: string;
  object_type: string;
  title: string;
  status: string;
  sensitivity: string;
  depth: number;
};

type GraphEdge = {
  relationship_id: string;
  from_id: string;
  to_id: string;
  relationship_type: string;
  status: string;
  evidence_chunk_ids: string[];
  depth: number;
};

type NavigationLink = {
  from_object_id: string;
  to_object_id: string;
  to_title: string;
};

type GraphView = {
  root: string;
  depth: number;
  node_limit: number;
  capped: boolean;
  nodes: GraphNode[];
  edges: GraphEdge[];
  navigation_links: NavigationLink[];
  diagnostics: string[];
};

type SourceRecord = {
  source_id: string;
  original_raw_id: string;
  readable_raw_id: string;
  chunk_set_id: string;
  title: string;
  lifecycle_status: string;
  extraction_status: string;
  extraction_record_id: string;
  summary: string;
  key_points: string[];
  structure: string;
  candidate_assertions: CandidateAssertion[];
  candidate_relationships: CandidateRelationshipSummary[];
  candidate_classifications: string[];
};

type ExtractionRecord = {
  extraction_id: string;
  source_id: string | null;
  raw_id: string;
  chunk_set_id: string;
  model: string;
  prompt_template_id: string;
  prompt_template_sha256: string;
  input_chunks: CitationReference[];
  output_sha256: string | null;
  attempt_count: number;
  state: string;
};

type ProposalTarget = {
  object_id: string;
  object_title: string;
  object_type: string;
  file_path: string | null;
  new_object: boolean;
  candidate_status_before: string | null;
  assertion_id: string | null;
};

type ValidationProblem = {
  rule: string;
  message: string;
};

type QuarantineRecord = {
  quarantine_id: string;
  file_path: string;
  object_id: string;
  object_type: string;
  created_at: string;
  errors: ValidationProblem[];
  content_sha256: string;
  restored_from_commit: string | null;
  guidance: string;
};

type EditOutcome = {
  file_path: string;
  object_id: string;
  object_type: string;
  state: "proposal" | "quarantined" | "unchanged";
  proposal_id: string | null;
  quarantine_id: string | null;
  errors: ValidationProblem[];
};

type EditScanReport = {
  observed: number;
  proposals: EditOutcome[];
  quarantined: EditOutcome[];
  unchanged: EditOutcome[];
};

type ProposalApplication = {
  result: string;
  actor: string;
  at: string;
  base_commit: string | null;
  commit_subject: string | null;
  error: string | null;
};

type Proposal = {
  proposal_id: string;
  title: string;
  kind: string;
  status: string;
  created_from: string;
  candidate_id: string | null;
  source_id: string | null;
  extraction_id: string | null;
  target: ProposalTarget;
  affected_ids: string[];
  evidence_chunk_ids: string[];
  sensitivity: string;
  author: string;
  risk: string;
  validation_hash: string | null;
  validation_result: string | null;
  validation_errors: string[];
  validation: string;
  approver: string | null;
  applied_commit_subject: string | null;
  application: ProposalApplication | null;
  application_commit: string | null;
  reason: string;
  evidence: string;
  before: string;
  after: string;
  created_at: string;
};

type Assertion = {
  assertion_id: string;
  page_id: string;
  candidate_id: string | null;
  text: string;
  status: string;
  evidence_chunk_ids: string[];
};

type SearchHit = {
  object_id: string;
  object_type: string;
  assertion_id: string | null;
  title: string;
  snippet: string;
  score: number;
  lifecycle_status: string;
  sensitivity: string;
  source_id: string | null;
  evidence_chunk_ids: string[];
};

type SearchGroup = {
  group_id: string;
  page_id: string | null;
  title: string;
  lifecycle_status: string;
  sensitivity: string;
  hits: SearchHit[];
};

type SearchResults = {
  query: string;
  mode: string;
  total: number;
  returned: number;
  groups: SearchGroup[];
};

type QueryTokenUsage = {
  prompt_tokens: number;
  completion_tokens: number;
  total_tokens: number;
};

type QueryCitation = {
  citation_id: number;
  assertion_id: string;
  chunk_id: string;
  chunk_set_id: string;
  chunk_sha256: string;
  source_id: string;
  original_raw_id: string;
};

type QueryToolInvocation = {
  invocation_id: string;
  run_id: string;
  sequence_number: number;
  tool_name: string;
  grant_id: string;
  capability: string;
  authorization_mode: string;
  state: string;
  argument_summary: string;
  result_sha256: string;
  result_size_bytes: number;
  duration_ms: number;
  error: string | null;
};

type QueryRun = {
  run_id: string;
  grant_id: string;
  state: string;
  answer_markdown: string | null;
  insufficient_evidence: boolean;
  citations: QueryCitation[];
  evidence_bundle_sha256: string;
  attempted_retrieval: { object_ids: string[]; session_id: string | null };
  token_usage: QueryTokenUsage;
  error: string | null;
  created_at: string;
  completed_at: string | null;
  tool_invocations: QueryToolInvocation[];
};

type FeedbackConfirmation = {
  interaction: {
    interaction_id: string;
    run_id: string;
    feedback_action: string;
    feedback_text: string;
    content_sha256: string;
  };
  extraction: {
    feedback_extraction_id: string;
    state: string;
    candidate_id: string | null;
    proposal_id: string | null;
    scope_warning: string | null;
  };
  proposal: Pick<Proposal, "proposal_id" | "status" | "target"> | null;
};

type CitationAnchor = {
  chunk_id: string;
  chunk_set_id: string | null;
  content_sha256: string | null;
  resolves: boolean;
};

type ChunkLineage = {
  chunk_id: string;
  chunk_set_id: string;
  content_sha256: string;
  readable_raw: { raw_id: string; original_filename: string; manifest_path: string } | null;
  original_raw: { raw_id: string; original_filename: string; manifest_path: string } | null;
};

type AssertionView = {
  assertion_id: string;
  page_id: string;
  label: string;
  text: string;
  status: string;
  sensitivity: string;
  citations: CitationAnchor[];
  lineage: ChunkLineage[];
};

type PageView = {
  page_id: string;
  title: string;
  status: string;
  sensitivity: string;
  summary: string;
  markdown: string;
  file_path: string;
  assertions: AssertionView[];
  sources: { source_id: string; title: string }[];
};

type SourceView = {
  source_id: string;
  title: string;
  status: string;
  summary: string;
  key_points: string[];
  structure: string;
  original_raw_id: string;
  readable_raw_id: string;
  chunk_set_id: string;
  candidate_assertions: {
    candidate_id: string;
    text: string;
    lifecycle_status: string;
    promoted_assertion_id: string | null;
  }[];
  chunks: { chunk_id: string; ordinal: number; heading_path: string[] }[];
  primary_area_id?: string | null;
  topics?: string[];
  candidate_area_hints?: CandidateAreaSummary[];
  candidate_topic_hints?: CandidateTopicSummary[];
};

type ChunkView = {
  chunk_id: string;
  chunk_set_id: string;
  ordinal: number;
  heading_path: string[];
  content_sha256: string;
  text: string;
  lineage: {
    chunk_id: string;
    readable_raw: { raw_id: string; original_filename: string; manifest_path: string } | null;
    original_raw: { raw_id: string; original_filename: string; manifest_path: string } | null;
  } | null;
};

type AreaLineage = {
  candidate_area_id: string;
  source_id: string;
  extraction_record_id: string;
  confidence: number;
  promoted_at: string;
};

type AreaView = {
  area_id: string;
  title: string;
  aliases: string[];
  status: string;
  sensitivity: string;
  inclusion_criteria: string;
  related_pages: { object_id: string; title: string }[];
  candidate_lineage: AreaLineage[];
  history: string[];
  file_path: string;
  created_at: string;
  updated_at: string;
};

type CandidateAreaSummary = {
  candidate_area_id: string;
  title: string;
  aliases: string[];
  confidence: number;
  inclusion_criteria: string;
  lifecycle_status: string;
  promoted_area_id: string | null;
  citations: CitationAnchor[];
  source_id: string;
  extraction_record_id: string;
};

type CandidateTopicSummary = {
  candidate_topic_id: string;
  title: string;
  confidence: number;
  lifecycle_status: string;
  citations: CitationAnchor[];
  source_id: string;
  extraction_record_id: string;
};

type AreaCatalog = {
  areas: AreaView[];
  candidate_areas: CandidateAreaSummary[];
  candidate_topics: CandidateTopicSummary[];
};

type DisputeAssertion = {
  assertion_id: string;
  page_id: string;
  label: string;
  text: string;
  status: string;
  citations: CitationAnchor[];
};

type Dispute = {
  dispute_id: string;
  title: string;
  status: string;
  sensitivity: string;
  side_a: DisputeAssertion;
  side_b: DisputeAssertion;
  resolution: string | null;
  selected_assertion_id: string | null;
  conflict: string;
  evidence: string;
  temporal_scope: string;
  resolution_note: string;
  history: string[];
  file_path: string;
  created_at: string;
  updated_at: string;
};

type ApiEnvelope<T> = {
  data: T | null;
  error: { code: string; message: string } | null;
};

const GRAPH_WIDTH = 660;
const GRAPH_HEIGHT = 420;

const PROMOTABLE_RELATIONSHIP_STATUSES = ["new", "validated", "proposed"];

function GraphCanvas({ graph }: { graph: GraphView }) {
  const container = useRef<HTMLDivElement | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  useEffect(() => {
    if (!container.current) {
      return;
    }
    setFailure(null);
    let instance: cytoscape.Core | null = null;
    try {
      instance = cytoscape({
        container: container.current,
        elements: [
          ...graph.nodes.map((node) => ({
            data: {
              id: node.object_id,
              label: node.title,
              root: node.object_id === graph.root ? 1 : 0,
            },
          })),
          ...graph.edges.map((edge) => ({
            data: {
              id: edge.relationship_id,
              source: edge.from_id,
              target: edge.to_id,
              label: edge.relationship_type,
            },
          })),
        ],
        layout: {
          name: "breadthfirst",
          directed: true,
          roots: [graph.root],
          padding: 24,
        },
        style: [
          {
            selector: "node",
            style: {
              "background-color": "#dde6f0",
              "border-color": "#33557f",
              "border-width": 1.5,
              label: "data(label)",
              "font-size": 9,
              "text-valign": "bottom",
              "text-margin-y": 4,
              width: 26,
              height: 26,
            },
          },
          {
            selector: "node[root = 1]",
            style: {
              "background-color": "#33557f",
              color: "#ffffff",
              width: 38,
              height: 38,
            },
          },
          {
            selector: "edge",
            style: {
              "curve-style": "bezier",
              "line-color": "#8899aa",
              "target-arrow-color": "#8899aa",
              "target-arrow-shape": "triangle",
              label: "data(label)",
              "font-size": 8,
              "text-rotation": "autorotate",
              width: 1.5,
            },
          },
        ],
      });
    } catch (error) {
      setFailure(String(error));
    }
    return () => instance?.destroy();
  }, [graph]);
  return (
    <div>
      {failure ? (
        <p role="alert">{`The graph canvas is unavailable: ${failure}`}</p>
      ) : null}
      <div
        aria-label="The governed knowledge graph"
        ref={container}
        role="img"
        style={{ height: GRAPH_HEIGHT, width: GRAPH_WIDTH }}
      />
    </div>
  );
}

async function fetchEnvelope<T>(
  path: string,
  token: string,
  method = "GET",
  body?: unknown,
): Promise<ApiEnvelope<T>> {
  const response = await fetch(path, {
    method,
    headers: {
      Authorization: `Bearer ${token}`,
      ...(body === undefined ? {} : { "Content-Type": "application/json" }),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const payload: ApiEnvelope<T> = await response.json();
  if (!response.ok || payload.error) {
    throw new Error(payload.error?.message ?? "Request failed");
  }
  return payload;
}

export default function App() {
  const [token, setToken] = useState("");
  const [submittedToken, setSubmittedToken] = useState("");
  const [mode, setMode] = useState<"loading" | "setup" | "app">("loading");
  const [setupToken, setSetupToken] = useState("");
  const [setupStatus, setSetupStatus] = useState<SetupStatus | null>(null);
  const [proposalStatus, setProposalStatus] = useState("");
  const [proposalKind, setProposalKind] = useState("");
  const [searchTerm, setSearchTerm] = useState("");
  const [submittedSearch, setSubmittedSearch] = useState("");
  const [selectedObject, setSelectedObject] = useState<{
    kind: "page" | "assertion" | "source" | "chunk";
    id: string;
  } | null>(null);
  const [graphRoot, setGraphRoot] = useState("");
  const [submittedGraphRoot, setSubmittedGraphRoot] = useState("");
  const [queryTerm, setQueryTerm] = useState("");
  const [feedbackAction, setFeedbackAction] = useState("new_claim");
  const [feedbackText, setFeedbackText] = useState("");
  const [assignmentObjectId, setAssignmentObjectId] = useState("");
  const [assignmentAreaId, setAssignmentAreaId] = useState("");
  const [assignmentTopics, setAssignmentTopics] = useState("");
  const [disputeStatus, setDisputeStatus] = useState("");
  const [disputeTitle, setDisputeTitle] = useState("");
  const [disputeSideA, setDisputeSideA] = useState("");
  const [disputeSideB, setDisputeSideB] = useState("");
  const [disputeTemporalScope, setDisputeTemporalScope] = useState("");
  const [disputeChunkSetId, setDisputeChunkSetId] = useState("");
  const [disputeChunkId, setDisputeChunkId] = useState("");
  const [disputeChunkSha256, setDisputeChunkSha256] = useState("");
  const [resolutionDisputeId, setResolutionDisputeId] = useState("");
  const [resolutionOutcome, setResolutionOutcome] = useState("for");
  const [resolutionSelectedAssertion, setResolutionSelectedAssertion] =
    useState("");
  const [synthesisPageId, setSynthesisPageId] = useState("");
  const [synthesisText, setSynthesisText] = useState("");
  useEffect(() => {
    const stored = readStoredToken();
    if (stored) {
      setToken(stored);
      setSubmittedToken(stored);
    }
    let cancelled = false;
    async function probe() {
      try {
        const response = await fetch("/api/v1/setup/status", {
          headers: { Accept: "application/json" },
        });
        if (response.status === 401) {
          if (!cancelled) {
            setMode("app");
          }
          return;
        }
        if (!response.ok) {
          throw new Error("the daemon did not answer the setup probe");
        }
        const payload = await response.json();
        if (payload?.data?.bound !== false) {
          if (!cancelled) {
            setMode("app");
          }
          return;
        }
        const session = await fetch("/api/v1/setup/session", {
          headers: { Accept: "application/json" },
        });
        const sessionPayload = await session.json();
        if (cancelled) {
          return;
        }
        setSetupStatus(payload?.data ?? null);
        setSetupToken(sessionPayload?.data?.token ?? "");
        setMode("setup");
      } catch {
        if (!cancelled) {
          setMode("app");
        }
      }
    }
    void probe();
    return () => {
      cancelled = true;
    };
  }, []);
  const queryClient = useQueryClient();
  const statusQuery = useQuery({
    enabled: submittedToken.length > 0,
    queryFn: async (): Promise<ApiEnvelope<Status>> => {
      return fetchEnvelope<Status>("/api/v1/status", submittedToken);
    },
    queryKey: ["status", submittedToken],
    retry: false,
  });
  const rawsQuery = useQuery({
    enabled: submittedToken.length > 0,
    queryFn: async (): Promise<RawRecord[]> => {
      const payload = await fetchEnvelope<RawRecord[]>(
        "/api/v1/raws",
        submittedToken,
      );
      return payload.data ?? [];
    },
    queryKey: ["raws", submittedToken],
    retry: false,
  });
  const syncStatusQuery = useQuery({
    enabled: submittedToken.length > 0,
    queryFn: async (): Promise<SyncStatus | null> => {
      const payload = await fetchEnvelope<SyncStatus>(
        "/api/v1/sync/status",
        submittedToken,
      );
      return payload.data && typeof payload.data.state === "string"
        ? payload.data
        : null;
    },
    queryKey: ["sync-status", submittedToken],
    retry: false,
  });
  const tasksQuery = useQuery({
    enabled: submittedToken.length > 0,
    queryFn: async (): Promise<TaskRecord[]> => {
      const payload = await fetchEnvelope<TaskRecord[]>(
        "/api/v1/tasks",
        submittedToken,
      );
      return payload.data ?? [];
    },
    queryKey: ["tasks", submittedToken],
    retry: false,
  });
  const chunksQuery = useQuery({
    enabled: submittedToken.length > 0,
    queryFn: async (): Promise<ChunkRecord[]> => {
      const payload = await fetchEnvelope<ChunkRecord[]>(
        "/api/v1/chunks",
        submittedToken,
      );
      return payload.data ?? [];
    },
    queryKey: ["chunks", submittedToken],
    retry: false,
  });
  const sourcesQuery = useQuery({
    enabled: submittedToken.length > 0,
    queryFn: async (): Promise<SourceRecord[]> => {
      const payload = await fetchEnvelope<SourceRecord[]>(
        "/api/v1/sources",
        submittedToken,
      );
      return payload.data ?? [];
    },
    queryKey: ["sources", submittedToken],
    retry: false,
  });
  const extractionRecordsQuery = useQuery({
    enabled: submittedToken.length > 0,
    queryFn: async (): Promise<ExtractionRecord[]> => {
      const payload = await fetchEnvelope<ExtractionRecord[]>(
        "/api/v1/extraction-records",
        submittedToken,
      );
      return payload.data ?? [];
    },
    queryKey: ["extraction-records", submittedToken],
    retry: false,
  });
  const proposalsQuery = useQuery({
    enabled: submittedToken.length > 0,
    queryFn: async (): Promise<Proposal[]> => {
      const parameters = new URLSearchParams();
      if (proposalStatus) parameters.set("status", proposalStatus);
      if (proposalKind) parameters.set("kind", proposalKind);
      const suffix = parameters.toString();
      const payload = await fetchEnvelope<Proposal[]>(
        suffix ? `/api/v1/proposals?${suffix}` : "/api/v1/proposals",
        submittedToken,
      );
      return payload.data ?? [];
    },
    queryKey: ["proposals", submittedToken, proposalStatus, proposalKind],
    retry: false,
  });
  const assertionsQuery = useQuery({
    enabled: submittedToken.length > 0,
    queryFn: async (): Promise<Assertion[]> => {
      const payload = await fetchEnvelope<Assertion[]>(
        "/api/v1/assertions",
        submittedToken,
      );
      return payload.data ?? [];
    },
    queryKey: ["assertions", submittedToken],
    retry: false,
  });
  const quarantineQuery = useQuery({
    enabled: submittedToken.length > 0,
    queryFn: async (): Promise<QuarantineRecord[]> => {
      const payload = await fetchEnvelope<QuarantineRecord[]>(
        "/api/v1/quarantine",
        submittedToken,
      );
      return payload.data ?? [];
    },
    queryKey: ["quarantine", submittedToken],
    retry: false,
  });
  const candidateRelationshipsQuery = useQuery({
    enabled: submittedToken.length > 0,
    queryFn: async (): Promise<CandidateRelationshipSummary[]> => {
      const payload = await fetchEnvelope<CandidateRelationshipSummary[]>(
        "/api/v1/candidate-relationships",
        submittedToken,
      );
      return payload.data ?? [];
    },
    queryKey: ["candidate-relationships", submittedToken],
    retry: false,
  });
  const areasQuery = useQuery({
    enabled: submittedToken.length > 0,
    queryFn: async (): Promise<AreaCatalog> => {
      const payload = await fetchEnvelope<AreaCatalog>(
        "/api/v1/areas",
        submittedToken,
      );
      const catalog = payload.data;
      return catalog && Array.isArray(catalog.areas)
        ? catalog
        : { areas: [], candidate_areas: [], candidate_topics: [] };
    },
    queryKey: ["areas", submittedToken],
    retry: false,
  });
  const disputesQuery = useQuery({
    enabled: submittedToken.length > 0,
    queryFn: async (): Promise<Dispute[]> => {
      const suffix = disputeStatus ? `?status=${encodeURIComponent(disputeStatus)}` : "";
      const payload = await fetchEnvelope<Dispute[]>(
        `/api/v1/disputes${suffix}`,
        submittedToken,
      );
      return Array.isArray(payload.data) ? payload.data : [];
    },
    queryKey: ["disputes", submittedToken, disputeStatus],
    retry: false,
  });
  const graphQuery = useQuery({
    enabled: submittedToken.length > 0 && submittedGraphRoot.length > 0,
    queryFn: async (): Promise<GraphView | null> => {
      const payload = await fetchEnvelope<GraphView>(
        `/api/v1/graph?root=${encodeURIComponent(submittedGraphRoot)}`,
        submittedToken,
      );
      return payload.data;
    },
    queryKey: ["graph", submittedToken, submittedGraphRoot],
    retry: false,
  });

  const searchQuery = useQuery({
    enabled: submittedSearch.length > 0 && submittedToken.length > 0,
    queryFn: async (): Promise<SearchResults | null> => {
      const payload = await fetchEnvelope<SearchResults>(
        `/api/v1/search?q=${encodeURIComponent(submittedSearch)}`,
        submittedToken,
      );
      return payload.data;
    },
    queryKey: ["search", submittedToken, submittedSearch],
    retry: false,
  });
  const refreshKnowledge = async () => {
    await queryClient.invalidateQueries({ queryKey: ["proposals"] });
    await queryClient.invalidateQueries({ queryKey: ["assertions"] });
    await queryClient.invalidateQueries({ queryKey: ["sources"] });
    await queryClient.invalidateQueries({ queryKey: ["areas"] });
    await queryClient.invalidateQueries({ queryKey: ["disputes"] });
  };
  const changeResidency = useMutation({
    mutationFn: async (input: { rawId: string; action: string; targetStatus?: string }) => {
      await fetchEnvelope(
        `/api/v1/raws/${input.rawId}/lifecycle`,
        submittedToken,
        "POST",
        {
          action: input.action,
          target_status: input.targetStatus,
        },
      );
    },
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["raws"] }),
  });
  const runSync = useMutation({
    mutationFn: async () => {
      await fetchEnvelope("/api/v1/sync/run", submittedToken, "POST");
    },
    onSuccess: () =>
      queryClient.invalidateQueries({ queryKey: ["sync-status"] }),
  });
  const queryMutation = useMutation({
    mutationFn: async (): Promise<QueryRun> => {
      const payload = await fetchEnvelope<QueryRun>(
        "/api/v1/query",
        submittedToken,
        "POST",
        {
          query: queryTerm,
          filters: { max_sensitivity: "local-only" },
        },
      );
      return payload.data as QueryRun;
    },
  });
  const confirmFeedbackMutation = useMutation({
    mutationFn: async (runId: string): Promise<FeedbackConfirmation> => {
      const payload = await fetchEnvelope<FeedbackConfirmation>(
        `/api/v1/query/runs/${runId}/feedback`,
        submittedToken,
        "POST",
        {
          feedback_action: feedbackAction,
          feedback_text: feedbackText,
          actor: "local-user",
        },
      );
      return payload.data as FeedbackConfirmation;
    },
    onSuccess: refreshKnowledge,
  });
  const readQuery = useQuery({
    enabled: selectedObject !== null && submittedToken.length > 0,
    queryFn: async (): Promise<
      PageView | AssertionView | SourceView | ChunkView | null
    > => {
      if (!selectedObject) {
        return null;
      }
      const path =
        selectedObject.kind === "page"
          ? `/api/v1/pages/${selectedObject.id}`
          : selectedObject.kind === "assertion"
            ? `/api/v1/assertions/${selectedObject.id}`
            : selectedObject.kind === "source"
              ? `/api/v1/sources/${selectedObject.id}`
              : `/api/v1/chunks/${selectedObject.id}`;
      const payload = await fetchEnvelope<
        PageView | AssertionView | SourceView | ChunkView
      >(path, submittedToken);
      return payload.data;
    },
    queryKey: ["read", submittedToken, selectedObject],
    retry: false,
  });
  const createProposalMutation = useMutation({
    mutationFn: async (candidateId: string) => {
      const payload = await fetchEnvelope<Proposal>(
        "/api/v1/proposals",
        submittedToken,
        "POST",
        {
          kind: "candidate_assertion_promotion",
          candidate_id: candidateId,
          reason: "Promote this candidate assertion into canonical knowledge.",
        },
      );
      return payload.data;
    },
    onSuccess: refreshKnowledge,
  });
  const approveProposalMutation = useMutation({
    mutationFn: async (proposalId: string) => {
      const payload = await fetchEnvelope<{ result: string }>(
        `/api/v1/proposals/${proposalId}/approve`,
        submittedToken,
        "POST",
        { actor: "local-user" },
      );
      return payload.data;
    },
    onSuccess: refreshKnowledge,
  });
  const rejectProposalMutation = useMutation({
    mutationFn: async (proposalId: string) => {
      const payload = await fetchEnvelope<{ result: string }>(
        `/api/v1/proposals/${proposalId}/reject`,
        submittedToken,
        "POST",
        { actor: "local-user", reason: "rejected from the review surface" },
      );
      return payload.data;
    },
    onSuccess: refreshKnowledge,
  });
  const scanEditsMutation = useMutation({
    mutationFn: async (): Promise<EditScanReport> => {
      const payload = await fetchEnvelope<EditScanReport>(
        "/api/v1/edits/scan",
        submittedToken,
        "POST",
        {},
      );
      return payload.data ?? {
        observed: 0,
        proposals: [],
        quarantined: [],
        unchanged: [],
      };
    },
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: ["quarantine"] });
      await queryClient.invalidateQueries({ queryKey: ["proposals"] });
    },
  });
  const createRelationshipProposalMutation = useMutation({
    mutationFn: async (candidateRelationshipId: string) => {
      const payload = await fetchEnvelope<Proposal>(
        "/api/v1/proposals",
        submittedToken,
        "POST",
        {
          kind: "candidate_relationship_promotion",
          candidate_relationship_id: candidateRelationshipId,
          reason: "Promote this candidate relationship into the governed graph.",
        },
      );
      return payload.data;
    },
    onSuccess: refreshKnowledge,
  });
  const createAreaProposalMutation = useMutation({
    mutationFn: async (request: Record<string, unknown>) => {
      const payload = await fetchEnvelope<Proposal>(
        "/api/v1/proposals",
        submittedToken,
        "POST",
        request,
      );
      return payload.data as Proposal;
    },
    onSuccess: refreshKnowledge,
  });
  const createDisputeProposalMutation = useMutation({
    mutationFn: async (request: Record<string, unknown>) => {
      const payload = await fetchEnvelope<Proposal>(
        "/api/v1/proposals",
        submittedToken,
        "POST",
        request,
      );
      return payload.data as Proposal;
    },
    onSuccess: refreshKnowledge,
  });

  function connect(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const value = token.trim();
    if (!value) {
      return;
    }
    storeToken(value);
    setSubmittedToken(value);
  }

  function handleSetupReady(outcome: SetupOutcome) {
    storeToken(outcome.token);
    setToken(outcome.token);
    setSubmittedToken(outcome.token);
    setMode("app");
  }

  function runSearch(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSubmittedSearch(searchTerm);
    setSelectedObject(null);
  }

  function disputeCitation() {
    return {
      chunk_set_id: disputeChunkSetId.trim(),
      chunk_id: disputeChunkId.trim(),
      content_sha256: disputeChunkSha256.trim(),
    };
  }

  if (mode === "loading") {
    return (
      <main>
        <h1>LLMCorpus</h1>
        <p>Governed local corpus system</p>
        <pre>Starting the daemon interface…</pre>
      </main>
    );
  }

  if (mode === "setup") {
    return (
      <main>
        <h1>LLMCorpus</h1>
        <p>Governed local corpus system</p>
        <SetupWizard
          token={setupToken}
          status={setupStatus}
          onReady={handleSetupReady}
        />
      </main>
    );
  }

  return (
    <main>
      <h1>LLMCorpus</h1>
      <p>Governed local corpus system</p>
      <form onSubmit={connect}>
        <label htmlFor="token">Bearer token</label>
        <input
          id="token"
          autoComplete="off"
          onChange={(event) => setToken(event.target.value)}
          type="password"
          value={token}
        />
        <button type="submit">Connect</button>
      </form>
      {statusQuery.isError ? (
        <pre role="alert">{String(statusQuery.error)}</pre>
      ) : null}
      {statusQuery.data?.data ? (
        <pre>
          <span>{`Schema ${statusQuery.data.data.schema_version}`}</span>
          <span>{`Daemon ${statusQuery.data.data.daemon_id}`}</span>
          <span>
            {statusQuery.data.data.index_ready
              ? "Index ready"
              : "Index unavailable"}
          </span>
        </pre>
      ) : (
        <pre>Not connected</pre>
      )}
      <section>
        <h2>Sources</h2>
        {sourcesQuery.data?.map((source) => (
          <article key={source.source_id}>
            <h3>{source.title}</h3>
            <span>{source.source_id}</span>
            <span>{`Original Raw ${source.original_raw_id}`}</span>
            <span>{`Readable Raw ${source.readable_raw_id}`}</span>
            <span>{`Chunk Set ${source.chunk_set_id}`}</span>
            <span>{`Extraction ${source.extraction_status}`}</span>
            <span>{`Lifecycle ${source.lifecycle_status}`}</span>
            <h4>Summary</h4>
            <p>{source.summary}</p>
            <h4>Key Points</h4>
            <ul>
              {source.key_points.map((point) => (
                <li key={point}>{point}</li>
              ))}
            </ul>
            <h4>Structure</h4>
            <p>{source.structure}</p>
            <h4>Candidate Classifications</h4>
            <ul>
              {source.candidate_classifications.map((classification) => (
                <li key={classification}>{classification}</li>
              ))}
            </ul>
            <h4>Candidate Assertions</h4>
            {source.candidate_assertions.map((candidate) => (
              <article key={candidate.candidate_id}>
                <span>{`Confidence ${candidate.confidence.toFixed(2)}`}</span>
                <span>{`Classification ${candidate.classification}`}</span>
                <span>{`Lifecycle ${candidate.lifecycle_status}`}</span>
                <p>{candidate.text}</p>
                <span>{`Evidence ${candidate.citations.map((citation) => citation.chunk_id).join(", ")}`}</span>
                {candidate.lifecycle_status === "new" ? (
                  <button
                    onClick={() =>
                      createProposalMutation.mutate(candidate.candidate_id)
                    }
                    type="button"
                  >
                    Propose promotion
                  </button>
                ) : null}
              </article>
            ))}
            <h4>Candidate Relationships</h4>
            {source.candidate_relationships.map((candidate) => (
              <article key={candidate.candidate_relationship_id}>
                <span>{`Confidence ${candidate.confidence.toFixed(2)}`}</span>
                <span>{`Relation ${candidate.relation_type}`}</span>
                <span>{`From ${candidate.from_page_title}`}</span>
                <span>{`From ID ${candidate.from_page_id ?? "unresolved"}`}</span>
                <span>{`Target ${candidate.to_page_title}`}</span>
                <span>{`Target ID ${candidate.to_page_id ?? "unresolved"}`}</span>
              </article>
            ))}
            <h4>Related Wiki Pages</h4>
            <p>None</p>
          </article>
        ))}
      </section>
      <section>
        <h2>Areas</h2>
        {areasQuery.isError ? (
          <pre role="alert">{String(areasQuery.error)}</pre>
        ) : null}
        <h3>Confirmed Areas</h3>
        {(areasQuery.data?.areas ?? []).length === 0 ? (
          <p>No confirmed Areas</p>
        ) : null}
        {(areasQuery.data?.areas ?? []).map((area) => (
          <article key={area.area_id}>
            <h4>{area.title}</h4>
            <span>{`Confirmed Area ${area.area_id}`}</span>
            <span>{`Status ${area.status}`}</span>
            <span>{`Aliases ${area.aliases.join(", ") || "none"}`}</span>
            <span>{`File ${area.file_path}`}</span>
            <h5>Inclusion criteria</h5>
            <p>{area.inclusion_criteria || "None"}</p>
            <h5>Related pages</h5>
            <ul>
              {area.related_pages.map((page) => (
                <li key={page.object_id}>{`${page.object_id} ${page.title}`}</li>
              ))}
            </ul>
            <h5>History</h5>
            <ul>
              {area.history.map((entry) => (
                <li key={entry}>{entry}</li>
              ))}
            </ul>
            <h5>Candidate lineage</h5>
            {area.candidate_lineage.map((lineage) => (
              <span key={lineage.candidate_area_id}>
                {`${lineage.candidate_area_id} ${lineage.source_id}`}
              </span>
            ))}
          </article>
        ))}
        <h3>Candidate Area hints</h3>
        {(areasQuery.data?.candidate_areas ?? []).length === 0 ? (
          <p>No candidate Area hints</p>
        ) : null}
        {(areasQuery.data?.candidate_areas ?? []).map((hint) => (
          <article key={hint.candidate_area_id}>
            <h4>{hint.title}</h4>
            <span>{`Candidate hint ${hint.candidate_area_id}`}</span>
            <span>{`Status ${hint.lifecycle_status}`}</span>
            <span>{`Confidence ${hint.confidence.toFixed(2)}`}</span>
            <span>{`Source ${hint.source_id}`}</span>
            <span>{`Extraction ${hint.extraction_record_id}`}</span>
            <span>{`Aliases ${hint.aliases.join(", ") || "none"}`}</span>
            <span>
              {`Promoted ${hint.promoted_area_id ?? "not confirmed"}`}
            </span>
            <p>{hint.inclusion_criteria}</p>
            {PROMOTABLE_RELATIONSHIP_STATUSES.includes(hint.lifecycle_status) ? (
              <button
                onClick={() =>
                  createAreaProposalMutation.mutate({
                    kind: "candidate_area_promotion",
                    candidate_area_id: hint.candidate_area_id,
                    actor: "local-user",
                    reason: "Confirm this extraction hint as an Area.",
                  })
                }
                type="button"
              >
                Propose Area
              </button>
            ) : null}
          </article>
        ))}
        <h3>Candidate Topic hints</h3>
        {(areasQuery.data?.candidate_topics ?? []).length === 0 ? (
          <p>No candidate Topic hints</p>
        ) : null}
        {(areasQuery.data?.candidate_topics ?? []).map((hint) => (
          <article key={hint.candidate_topic_id}>
            <span>{`Candidate hint ${hint.candidate_topic_id}`}</span>
            <span>{hint.title}</span>
            <span>{`Status ${hint.lifecycle_status}`}</span>
            <span>{`Confidence ${hint.confidence.toFixed(2)}`}</span>
            <span>{`Source ${hint.source_id}`}</span>
          </article>
        ))}
        <h3>Assign classification</h3>
        <form
          onSubmit={(event) => {
            event.preventDefault();
            createAreaProposalMutation.mutate({
              kind: "area_assignment",
              object_id: assignmentObjectId,
              primary_area_id: assignmentAreaId || null,
              topics: assignmentTopics
                .split(",")
                .map((topic) => topic.trim())
                .filter(Boolean),
              actor: "local-user",
              reason: "Review this Source or Wiki classification.",
            });
          }}
        >
          <label htmlFor="assignment-object">Object id</label>
          <input
            id="assignment-object"
            onChange={(event) => setAssignmentObjectId(event.target.value)}
            type="text"
            value={assignmentObjectId}
          />
          <label htmlFor="assignment-area">Primary Area id</label>
          <input
            id="assignment-area"
            onChange={(event) => setAssignmentAreaId(event.target.value)}
            type="text"
            value={assignmentAreaId}
          />
          <label htmlFor="assignment-topics">Topics</label>
          <input
            id="assignment-topics"
            onChange={(event) => setAssignmentTopics(event.target.value)}
            type="text"
            value={assignmentTopics}
          />
          <button disabled={assignmentObjectId.trim().length === 0} type="submit">
            Propose assignment
          </button>
        </form>
        {createAreaProposalMutation.data ? (
          <span>
            {`Area proposal ${createAreaProposalMutation.data.proposal_id}`}
          </span>
        ) : null}
        {createAreaProposalMutation.isError ? (
          <pre role="alert">{String(createAreaProposalMutation.error)}</pre>
        ) : null}
      </section>
      <section>
        <h2>Disputes</h2>
        <label htmlFor="dispute-status">Dispute status</label>
        <select
          id="dispute-status"
          onChange={(event) => setDisputeStatus(event.target.value)}
          value={disputeStatus}
        >
          <option value="">All statuses</option>
          <option value="open">Open</option>
          <option value="resolving">Resolving</option>
          <option value="resolved">Resolved</option>
          <option value="obsolete">Obsolete</option>
        </select>
        {disputesQuery.isError ? (
          <pre role="alert">{String(disputesQuery.error)}</pre>
        ) : null}
        {(disputesQuery.data ?? []).length === 0 ? (
          <p>No Dispute Pages</p>
        ) : null}
        {(disputesQuery.data ?? []).map((dispute) => (
          <article key={dispute.dispute_id}>
            <h3>{dispute.title}</h3>
            <span>{dispute.dispute_id}</span>
            <span>{`Status ${dispute.status}`}</span>
            <span>{`Resolution ${dispute.resolution ?? "none"}`}</span>
            <span>{`Selected ${dispute.selected_assertion_id ?? "none"}`}</span>
            <span>{`Temporal ${dispute.temporal_scope}`}</span>
            <span>{`File ${dispute.file_path}`}</span>
            <h4>Side A</h4>
            <div>
              <span>{dispute.side_a.assertion_id}</span>
              <span>{`Lifecycle ${dispute.side_a.status}`}</span>
              <p>{dispute.side_a.text}</p>
            </div>
            <h4>Side B</h4>
            <div>
              <span>{dispute.side_b.assertion_id}</span>
              <span>{`Lifecycle ${dispute.side_b.status}`}</span>
              <p>{dispute.side_b.text}</p>
            </div>
            <h4>Conflict evidence</h4>
            <pre>{dispute.conflict}</pre>
            <pre>{dispute.evidence}</pre>
            <h4>History</h4>
            <ul>
              {dispute.history.map((entry) => (
                <li key={entry}>{entry}</li>
              ))}
            </ul>
            <button
              onClick={() => {
                setResolutionDisputeId(dispute.dispute_id);
                setResolutionSelectedAssertion(dispute.side_a.assertion_id);
              }}
              type="button"
            >
              Resolve this dispute
            </button>
          </article>
        ))}
        <h3>Create dispute</h3>
        <form
          onSubmit={(event) => {
            event.preventDefault();
            createDisputeProposalMutation.mutate({
              kind: "dispute_creation",
              dispute_creation: {
                title: disputeTitle,
                side_a_assertion_id: disputeSideA,
                side_b_assertion_id: disputeSideB,
                temporal_scope: disputeTemporalScope.trim() || null,
                citations: [disputeCitation()],
                reason: "Review the conflicting governed claims.",
                actor: "local-user",
              },
            });
          }}
        >
          <label htmlFor="dispute-title">Dispute title</label>
          <input
            id="dispute-title"
            onChange={(event) => setDisputeTitle(event.target.value)}
            type="text"
            value={disputeTitle}
          />
          <label htmlFor="dispute-side-a">Side A assertion id</label>
          <input
            id="dispute-side-a"
            onChange={(event) => setDisputeSideA(event.target.value)}
            type="text"
            value={disputeSideA}
          />
          <label htmlFor="dispute-side-b">Side B assertion id</label>
          <input
            id="dispute-side-b"
            onChange={(event) => setDisputeSideB(event.target.value)}
            type="text"
            value={disputeSideB}
          />
          <label htmlFor="dispute-temporal">Temporal scope</label>
          <input
            id="dispute-temporal"
            onChange={(event) => setDisputeTemporalScope(event.target.value)}
            type="text"
            value={disputeTemporalScope}
          />
          <label htmlFor="dispute-chunk-set">Citation chunk set</label>
          <input
            id="dispute-chunk-set"
            onChange={(event) => setDisputeChunkSetId(event.target.value)}
            type="text"
            value={disputeChunkSetId}
          />
          <label htmlFor="dispute-chunk">Citation chunk</label>
          <input
            id="dispute-chunk"
            onChange={(event) => setDisputeChunkId(event.target.value)}
            type="text"
            value={disputeChunkId}
          />
          <label htmlFor="dispute-sha">Citation SHA-256</label>
          <input
            id="dispute-sha"
            onChange={(event) => setDisputeChunkSha256(event.target.value)}
            type="text"
            value={disputeChunkSha256}
          />
          <button
            disabled={
              disputeTitle.trim().length === 0 ||
              disputeSideA.trim().length === 0 ||
              disputeSideB.trim().length === 0 ||
              disputeChunkSetId.trim().length === 0 ||
              disputeChunkId.trim().length === 0 ||
              disputeChunkSha256.trim().length === 0 ||
              disputeSideA.trim() === disputeSideB.trim()
            }
            type="submit"
          >
            Propose dispute
          </button>
        </form>
        <h3>Resolve dispute</h3>
        <form
          onSubmit={(event) => {
            event.preventDefault();
            const outcome =
              resolutionOutcome === "resolving" ? null : resolutionOutcome;
            const synthesis =
              outcome === "synthesis"
                ? {
                    target_page_id: synthesisPageId.trim(),
                    text: synthesisText,
                    citations: [disputeCitation()],
                  }
                : null;
            createDisputeProposalMutation.mutate({
              kind: "dispute_resolution",
              dispute_resolution: {
                dispute_id: resolutionDisputeId,
                target_status: outcome === null ? "resolving" : "resolved",
                outcome,
                selected_assertion_id:
                  outcome === "for" || outcome === "against"
                    ? resolutionSelectedAssertion
                    : null,
                temporal_scope: null,
                synthesis,
                reason: "Record the reviewed dispute resolution.",
                actor: "local-user",
              },
            });
          }}
        >
          <label htmlFor="resolution-dispute">Dispute id</label>
          <input
            id="resolution-dispute"
            onChange={(event) => setResolutionDisputeId(event.target.value)}
            type="text"
            value={resolutionDisputeId}
          />
          <label htmlFor="resolution-outcome">Resolution</label>
          <select
            id="resolution-outcome"
            onChange={(event) => setResolutionOutcome(event.target.value)}
            value={resolutionOutcome}
          >
            <option value="resolving">Start resolving</option>
            <option value="for">Resolved for selected side</option>
            <option value="against">Resolved against selected side</option>
            <option value="synthesis">Synthesis</option>
            <option value="temporal">Both remain active</option>
            <option value="obsolete">Obsolete</option>
          </select>
          <label htmlFor="resolution-selected">Selected assertion id</label>
          <input
            id="resolution-selected"
            onChange={(event) => setResolutionSelectedAssertion(event.target.value)}
            type="text"
            value={resolutionSelectedAssertion}
          />
          <label htmlFor="synthesis-page">Synthesis target page id</label>
          <input
            id="synthesis-page"
            onChange={(event) => setSynthesisPageId(event.target.value)}
            type="text"
            value={synthesisPageId}
          />
          <label htmlFor="synthesis-text">Synthesis text</label>
          <input
            id="synthesis-text"
            onChange={(event) => setSynthesisText(event.target.value)}
            type="text"
            value={synthesisText}
          />
          <button disabled={resolutionDisputeId.trim().length === 0} type="submit">
            Propose resolution
          </button>
        </form>
        {createDisputeProposalMutation.isPending ? (
          <p>Drafting dispute proposal…</p>
        ) : null}
        {createDisputeProposalMutation.data ? (
          <span>
            {`Dispute proposal ${createDisputeProposalMutation.data.proposal_id}`}
          </span>
        ) : null}
        {createDisputeProposalMutation.isError ? (
          <pre role="alert">{String(createDisputeProposalMutation.error)}</pre>
        ) : null}
      </section>
      <section>
        <h2>Chunks</h2>
        {chunksQuery.data?.map((chunk) => (
          <article key={chunk.chunk_id}>
            <span>{chunk.chunk_id}</span>
            <span>{`Chunk Set ${chunk.chunk_set_id}`}</span>
            <span>{`Original Raw ${chunk.original_raw_id}`}</span>
            <span>{`Readable Raw ${chunk.readable_raw_id}`}</span>
            <span>{`Heading ${chunk.heading_path.join(" > ") || "root"}`}</span>
            <span>{`Ordinal ${chunk.ordinal}`}</span>
            <span>{`Bytes ${chunk.byte_start}–${chunk.byte_end}`}</span>
            <span>{`SHA-256 ${chunk.content_sha256}`}</span>
            <pre>{chunk.text}</pre>
          </article>
        ))}
      </section>
      <section>
        <h2>Raw evidence</h2>
        <div aria-label="Git synchronization">
          <span>{`Git sync ${syncStatusQuery.data?.state ?? "unknown"}`}</span>
          <span>{`Ahead ${syncStatusQuery.data?.ahead_count ?? 0}`}</span>
          <span>{`Behind ${syncStatusQuery.data?.behind_count ?? 0}`}</span>
          <span>{`Divergent paths ${(syncStatusQuery.data?.divergent_paths ?? []).length}`}</span>
          {syncStatusQuery.data?.backup_branch ? (
            <span>{`Backup ${syncStatusQuery.data.backup_branch}`}</span>
          ) : null}
          <button
            disabled={runSync.isPending}
            onClick={() => runSync.mutate()}
            type="button"
          >
            Run Git sync
          </button>
        </div>
        {rawsQuery.data?.map((raw) => (
          <article key={raw.raw_id}>
            <span>{raw.raw_id}</span>
            <span>{raw.original_filename}</span>
            <span>{raw.upload_state}</span>
            <span>{raw.lifecycle}</span>
            <span>{raw.deduplication_state}</span>
            <span>{raw.content_sha256}</span>
            <span aria-label={`Residency ${raw.raw_id}`}>
              {raw.residency?.sync_state ?? "unknown"}
            </span>
            <button
              aria-label={`Pin ${raw.raw_id}`}
              disabled={changeResidency.isPending}
              onClick={() => changeResidency.mutate({ rawId: raw.raw_id, action: "set", targetStatus: "pinned" })}
              type="button"
            >
              Pin
            </button>
            <button
              aria-label={`Archive ${raw.raw_id}`}
              disabled={changeResidency.isPending}
              onClick={() => changeResidency.mutate({ rawId: raw.raw_id, action: "set", targetStatus: "archived" })}
              type="button"
            >
              Archive
            </button>
            <button
              aria-label={`Restore ${raw.raw_id}`}
              disabled={changeResidency.isPending}
              onClick={() => changeResidency.mutate({ rawId: raw.raw_id, action: "restore", targetStatus: "active" })}
              type="button"
            >
              Restore
            </button>
          </article>
        ))}
      </section>
      <section>
        <h2>Ingestion tasks</h2>
        {tasksQuery.data?.map((task) => (
          <article key={task.task_key}>
            <span>
              {task.state === "completed"
                ? "Task completed"
                : `Task ${task.state}`}
            </span>
            <span>{`${task.attempt_count} attempts`}</span>
          </article>
        ))}
      </section>
      <section>
        <h2>Extraction records</h2>
        {extractionRecordsQuery.data?.map((record) => (
          <article key={record.extraction_id}>
            <span>{record.extraction_id}</span>
            <span>{`State ${record.state}`}</span>
            <span>{`Attempts ${record.attempt_count}`}</span>
            <span>{`Model ${record.model}`}</span>
            <span>{`Template ${record.prompt_template_id}`}</span>
            <span>{`Template SHA-256 ${record.prompt_template_sha256}`}</span>
            <span>{`Raw ${record.raw_id}`}</span>
            <span>{`Chunk Set ${record.chunk_set_id}`}</span>
            <span>{`Evidence chunks ${record.input_chunks.length}`}</span>
          </article>
        ))}
      </section>
      <section>
        <h2>Search</h2>
        <form onSubmit={runSearch}>
          <label htmlFor="search-term">Search knowledge</label>
          <input
            id="search-term"
            onChange={(event) => setSearchTerm(event.target.value)}
            type="search"
            value={searchTerm}
          />
          <button type="submit">Search</button>
        </form>
        {searchQuery.isError ? (
          <pre role="alert">{String(searchQuery.error)}</pre>
        ) : null}
        {searchQuery.data ? (
          <p>{`${searchQuery.data.total} hits in ${searchQuery.data.groups.length} groups`}</p>
        ) : null}
        {searchQuery.data?.groups.map((group) => (
          <article key={group.group_id}>
            <h3>{group.title}</h3>
            <span>{`Lifecycle ${group.lifecycle_status}`}</span>
            <span>{`Sensitivity ${group.sensitivity}`}</span>
            {group.page_id ? (
              <>
                <button
                  onClick={() =>
                    setSelectedObject({ kind: "page", id: group.page_id as string })
                  }
                  type="button"
                >
                  Open page
                </button>
                <button
                  onClick={() => {
                    setGraphRoot(group.page_id as string);
                    setSubmittedGraphRoot(group.page_id as string);
                  }}
                  type="button"
                >
                  Show graph
                </button>
              </>
            ) : null}
            {group.hits.map((hit) => (
              <div key={hit.object_id}>
                <span>{`${hit.object_type} ${hit.title}`}</span>
                <span>{`Score ${hit.score.toFixed(3)}`}</span>
                <span>{`Lifecycle ${hit.lifecycle_status}`}</span>
                <span>{`Sensitivity ${hit.sensitivity}`}</span>
                <pre>{hit.snippet}</pre>
                <span>{`Evidence ${hit.evidence_chunk_ids.join(", ")}`}</span>
                {hit.assertion_id ? (
                  <button
                    onClick={() =>
                      setSelectedObject({
                        kind: "assertion",
                        id: hit.assertion_id as string,
                      })
                    }
                    type="button"
                  >
                    Open assertion
                  </button>
                ) : null}
              </div>
            ))}
          </article>
        ))}
      </section>
      <section>
        <h2>Governed answer</h2>
        <form
          onSubmit={(event) => {
            event.preventDefault();
            queryMutation.mutate();
          }}
        >
          <label htmlFor="query-term">Ask governed knowledge</label>
          <input
            id="query-term"
            onChange={(event) => setQueryTerm(event.target.value)}
            type="search"
            value={queryTerm}
          />
          <button disabled={queryMutation.isPending} type="submit">
            Ask
          </button>
        </form>
        {queryMutation.isPending ? <p>Running bounded retrieval…</p> : null}
        {queryMutation.isError ? (
          <pre role="alert">{String(queryMutation.error)}</pre>
        ) : null}
        {queryMutation.data ? (
          <article>
            <h3>
              {queryMutation.data.insufficient_evidence
                ? "Insufficient evidence"
                : "Answer"}
            </h3>
            <span>{`State ${queryMutation.data.state}`}</span>
            <span>
              {`Insufficient evidence ${queryMutation.data.insufficient_evidence ? "yes" : "no"}`}
            </span>
            <span>{`Run ${queryMutation.data.run_id}`}</span>
            <span>{`Bundle SHA-256 ${queryMutation.data.evidence_bundle_sha256}`}</span>
            <span>{`Tool Grant ${queryMutation.data.grant_id}`}</span>
            {queryMutation.data.error ? (
              <p role="alert">{queryMutation.data.error}</p>
            ) : null}
            {queryMutation.data.answer_markdown ? (
              <div>{queryMutation.data.answer_markdown}</div>
            ) : (
              <p>
                No factual answer was returned; attempted retrieval context is
                retained.
              </p>
            )}
            <h4>Structured citations</h4>
            {queryMutation.data.citations.map((citation) => (
              <div key={`${citation.citation_id}-${citation.chunk_id}`}>
                <span>{`Citation ${citation.citation_id}`}</span>
                <span>{`Assertion ${citation.assertion_id}`}</span>
                <span>{`Source ${citation.source_id}`}</span>
                <button
                  onClick={() =>
                    setSelectedObject({ kind: "chunk", id: citation.chunk_id })
                  }
                  type="button"
                >
                  Open chunk {citation.chunk_id}
                </button>
                <span>{`Lineage: ${citation.original_raw_id}`}</span>
              </div>
            ))}
            <h4>Tool audit</h4>
            {queryMutation.data.tool_invocations.map((invocation) => (
              <div key={invocation.invocation_id}>
                <span>{`#${invocation.sequence_number + 1} ${invocation.tool_name}`}</span>
                <span>{`${invocation.capability} (${invocation.authorization_mode})`}</span>
                <span>{`Grant ${invocation.grant_id}`}</span>
                <span>{`State ${invocation.state}`}</span>
                <span>{`${invocation.duration_ms} ms`}</span>
                <span>{`Result ${invocation.result_sha256}`}</span>
              </div>
            ))}
            <h4>Token usage</h4>
            <span>
              {`${queryMutation.data.token_usage.prompt_tokens} input / ${queryMutation.data.token_usage.completion_tokens} output / ${queryMutation.data.token_usage.total_tokens} total`}
            </span>
            <h4>Confirm feedback</h4>
            <form
              onSubmit={(event) => {
                event.preventDefault();
                confirmFeedbackMutation.mutate(queryMutation.data.run_id);
              }}
            >
              <label htmlFor="feedback-action">Feedback action</label>
              <select
                id="feedback-action"
                onChange={(event) => setFeedbackAction(event.target.value)}
                value={feedbackAction}
              >
                <option value="correction">Correction</option>
                <option value="contradiction">Contradiction</option>
                <option value="new_claim">New claim</option>
                <option value="new_page_candidate">New page candidate</option>
                <option value="merge_candidate">Merge candidate</option>
                <option value="split_candidate">Split candidate</option>
                <option value="scope_issue">Scope issue</option>
              </select>
              <label htmlFor="feedback-text">Feedback</label>
              <textarea
                id="feedback-text"
                onChange={(event) => setFeedbackText(event.target.value)}
                value={feedbackText}
              />
              <button disabled={feedbackText.trim().length === 0} type="submit">
                Confirm feedback
              </button>
            </form>
            {confirmFeedbackMutation.isPending ? (
              <p>Capturing governed feedback…</p>
            ) : null}
            {confirmFeedbackMutation.isError ? (
              <pre role="alert">{String(confirmFeedbackMutation.error)}</pre>
            ) : null}
            {confirmFeedbackMutation.data ? (
              <div>
                <span>Interaction captured</span>
                <span>
                  {`Interaction ${confirmFeedbackMutation.data.interaction.interaction_id}`}
                </span>
                <span>
                  {`Extraction ${confirmFeedbackMutation.data.extraction.feedback_extraction_id} ${confirmFeedbackMutation.data.extraction.state}`}
                </span>
                {confirmFeedbackMutation.data.extraction.candidate_id ? (
                  <>
                    <span>
                      {`Candidate ${confirmFeedbackMutation.data.extraction.candidate_id}`}
                    </span>
                    <span>
                      {`Candidate status ${
                        confirmFeedbackMutation.data.proposal?.target
                          .candidate_status_before ?? "unknown"
                      }`}
                    </span>
                  </>
                ) : null}
                {confirmFeedbackMutation.data.extraction.proposal_id ? (
                  <span>
                    {`Proposal ${confirmFeedbackMutation.data.extraction.proposal_id}`}
                  </span>
                ) : null}
                {confirmFeedbackMutation.data.extraction.scope_warning ? (
                  <span>
                    {`Scope warning ${confirmFeedbackMutation.data.extraction.scope_warning}`}
                  </span>
                ) : null}
              </div>
            ) : null}
          </article>
        ) : null}
      </section>
      <section>
        <h2>Reading</h2>
        {selectedObject ? (
          <p>{`Reading ${selectedObject.kind} ${selectedObject.id}`}</p>
        ) : (
          <p>Open a page or an assertion from the search results.</p>
        )}
        {readQuery.isError ? (
          <pre role="alert">{String(readQuery.error)}</pre>
        ) : null}
        {readQuery.data && "summary" in readQuery.data ? (
          <article>
            <h3>{(readQuery.data as PageView).title}</h3>
            <span>{(readQuery.data as PageView).page_id}</span>
            <span>{`Lifecycle ${(readQuery.data as PageView).status}`}</span>
            <span>{`Sensitivity ${(readQuery.data as PageView).sensitivity}`}</span>
            <button
              onClick={() => {
                const pageId = (readQuery.data as PageView).page_id;
                setGraphRoot(pageId);
                setSubmittedGraphRoot(pageId);
              }}
              type="button"
            >
              Show graph
            </button>
            <p>{(readQuery.data as PageView).summary}</p>
            <h4>Assertions</h4>
            {(readQuery.data as PageView).assertions.map((assertion) => (
              <div key={assertion.assertion_id}>
                <span>{assertion.assertion_id}</span>
                <span>{assertion.label}</span>
                <p>{assertion.text}</p>
                <span>{`Citations ${assertion.citations.map((citation) => citation.chunk_id).join(", ")}`}</span>
                <button
                  onClick={() =>
                    setSelectedObject({
                      kind: "assertion",
                      id: assertion.assertion_id,
                    })
                  }
                  type="button"
                >
                  Open assertion
                </button>
              </div>
            ))}
            <h4>Sources</h4>
            {(readQuery.data as PageView).sources.map((source) => (
              <div key={source.source_id}>
                <span>{`${source.source_id} ${source.title}`}</span>
                <button
                  onClick={() =>
                    setSelectedObject({ kind: "source", id: source.source_id })
                  }
                  type="button"
                >
                  Open source
                </button>
              </div>
            ))}
          </article>
        ) : null}
        {readQuery.data && "candidate_assertions" in readQuery.data ? (
          <article>
            <h3>{(readQuery.data as SourceView).title}</h3>
            <span>{(readQuery.data as SourceView).source_id}</span>
            <span>{`Lifecycle ${(readQuery.data as SourceView).status}`}</span>
            <span>{`Chunk Set ${(readQuery.data as SourceView).chunk_set_id}`}</span>
            <span>{`Original Raw ${(readQuery.data as SourceView).original_raw_id}`}</span>
            <span>{`Readable Raw ${(readQuery.data as SourceView).readable_raw_id}`}</span>
            <span>
              {`Primary Area ${(readQuery.data as SourceView).primary_area_id ?? "empty"}`}
            </span>
            <span>
              {`Topics ${(readQuery.data as SourceView).topics?.join(", ") || "none"}`}
            </span>
            <p>{(readQuery.data as SourceView).summary}</p>
            <h4>Key points</h4>
            {(readQuery.data as SourceView).key_points.map((point) => (
              <span key={point}>{point}</span>
            ))}
            <h4>Candidate assertions</h4>
            {(readQuery.data as SourceView).candidate_assertions.map((candidate) => (
              <div key={candidate.candidate_id}>
                <span>{candidate.candidate_id}</span>
                <span>{`Lifecycle ${candidate.lifecycle_status}`}</span>
                <span>{`Promoted ${candidate.promoted_assertion_id ?? "none"}`}</span>
                <p>{candidate.text}</p>
              </div>
            ))}
            <h4>Candidate Area hints</h4>
            {(readQuery.data as SourceView).candidate_area_hints?.map((hint) => (
              <div key={hint.candidate_area_id}>
                <span>{`Candidate hint ${hint.candidate_area_id}`}</span>
                <span>{`Status ${hint.lifecycle_status}`}</span>
                <span>{hint.title}</span>
              </div>
            ))}
            <h4>Candidate Topic hints</h4>
            {(readQuery.data as SourceView).candidate_topic_hints?.map((hint) => (
              <div key={hint.candidate_topic_id}>
                <span>{`Candidate hint ${hint.candidate_topic_id}`}</span>
                <span>{`Status ${hint.lifecycle_status}`}</span>
                <span>{hint.title}</span>
              </div>
            ))}
            <h4>Chunks</h4>
            {(readQuery.data as SourceView).chunks.map((chunk) => (
              <div key={chunk.chunk_id}>
                <span>{chunk.chunk_id}</span>
                <span>{`Ordinal ${chunk.ordinal}`}</span>
                <button
                  onClick={() =>
                    setSelectedObject({ kind: "chunk", id: chunk.chunk_id })
                  }
                  type="button"
                >
                  Open chunk
                </button>
              </div>
            ))}
          </article>
        ) : null}
        {readQuery.data && "ordinal" in readQuery.data ? (
          <article>
            <h3>{(readQuery.data as ChunkView).chunk_id}</h3>
            <span>{`Chunk Set ${(readQuery.data as ChunkView).chunk_set_id}`}</span>
            <span>{`Ordinal ${(readQuery.data as ChunkView).ordinal}`}</span>
            <span>{`Heading ${(readQuery.data as ChunkView).heading_path.join(" > ") || "root"}`}</span>
            <span>{(readQuery.data as ChunkView).content_sha256}</span>
            <pre>{(readQuery.data as ChunkView).text}</pre>
            <h4>Lineage</h4>
            <span>{`Readable Raw ${(readQuery.data as ChunkView).lineage?.readable_raw?.raw_id ?? "unresolved"}`}</span>
            <span>{`Original Raw ${(readQuery.data as ChunkView).lineage?.original_raw?.raw_id ?? "unresolved"}`}</span>
            <span>{`Manifest ${(readQuery.data as ChunkView).lineage?.original_raw?.manifest_path ?? "unresolved"}`}</span>
          </article>
        ) : null}
        {readQuery.data && "citations" in readQuery.data ? (
          <article>
            <h3>{(readQuery.data as AssertionView).label}</h3>
            <span>{(readQuery.data as AssertionView).assertion_id}</span>
            <span>{`Page ${(readQuery.data as AssertionView).page_id}`}</span>
            <span>{`Lifecycle ${(readQuery.data as AssertionView).status}`}</span>
            <span>{`Sensitivity ${(readQuery.data as AssertionView).sensitivity}`}</span>
            <p>{(readQuery.data as AssertionView).text}</p>
            <h4>Citation anchors</h4>
            {(readQuery.data as AssertionView).citations.map((citation) => (
              <div key={citation.chunk_id}>
                <span>
                  {`${citation.chunk_id} ${citation.chunk_set_id ?? "unresolved"} ${citation.content_sha256 ?? "unresolved"}`}
                </span>
                <button
                  onClick={() =>
                    setSelectedObject({ kind: "chunk", id: citation.chunk_id })
                  }
                  type="button"
                >
                  Open chunk
                </button>
              </div>
            ))}
            <h4>Lineage</h4>
            {(readQuery.data as AssertionView).lineage.map((lineage) => (
              <div key={lineage.chunk_id}>
                <span>{`Chunk ${lineage.chunk_id}`}</span>
                <span>{`Chunk Set ${lineage.chunk_set_id}`}</span>
                <span>{`Readable Raw ${lineage.readable_raw?.raw_id ?? "unresolved"}`}</span>
                <span>{`Original Raw ${lineage.original_raw?.raw_id ?? "unresolved"}`}</span>
                <span>{`Manifest ${lineage.original_raw?.manifest_path ?? "unresolved"}`}</span>
              </div>
            ))}
          </article>
        ) : null}
      </section>
      <section>
        <h2>Candidate relationships</h2>
        {candidateRelationshipsQuery.isError ? (
          <pre role="alert">{String(candidateRelationshipsQuery.error)}</pre>
        ) : null}
        {candidateRelationshipsQuery.data?.length === 0 ? (
          <p>No candidate relationships</p>
        ) : null}
        {candidateRelationshipsQuery.data?.map((candidate) => (
          <article key={candidate.candidate_relationship_id}>
            <h3>{candidate.candidate_relationship_id}</h3>
            <span>
              {`${candidate.from_page_title} -> ${candidate.to_page_title}`}
            </span>
            <span>{`From ${candidate.from_page_id ?? "unresolved"}`}</span>
            <span>{`To ${candidate.to_page_id ?? "unresolved"}`}</span>
            <span>{`Type ${candidate.relation_type}`}</span>
            <span>{`Confidence ${candidate.confidence.toFixed(2)}`}</span>
            <span>{`Status ${candidate.lifecycle_status}`}</span>
            <span>{`Source ${candidate.source_id}`}</span>
            <span>{`Extraction ${candidate.extraction_record_id}`}</span>
            <span>{`Relationship ${candidate.promoted_relationship_id ?? "none"}`}</span>
            {candidate.citations.map((citation) => (
              <span key={citation.chunk_id}>
                {`Evidence ${citation.chunk_id}`}
              </span>
            ))}
            {PROMOTABLE_RELATIONSHIP_STATUSES.includes(
              candidate.lifecycle_status,
            ) ? (
              <button
                onClick={() =>
                  createRelationshipProposalMutation.mutate(
                    candidate.candidate_relationship_id,
                  )
                }
                type="button"
              >
                Promote relationship
              </button>
            ) : null}
          </article>
        ))}
      </section>
      <section>
        <h2>Knowledge graph</h2>
        <form
          onSubmit={(event) => {
            event.preventDefault();
            setSubmittedGraphRoot(graphRoot.trim());
          }}
        >
          <label htmlFor="graph-root">Root page id</label>
          <input
            id="graph-root"
            onChange={(event) => setGraphRoot(event.target.value)}
            type="text"
            value={graphRoot}
          />
          <button type="submit">Load graph</button>
        </form>
        {graphQuery.isError ? (
          <pre role="alert">{String(graphQuery.error)}</pre>
        ) : null}
        {graphQuery.data ? (
          <div>
            <span>{`Root ${graphQuery.data.root}`}</span>
            <span>{`Depth ${graphQuery.data.depth}`}</span>
            <span>{`Nodes ${graphQuery.data.nodes.length}`}</span>
            <span>{`Edges ${graphQuery.data.edges.length}`}</span>
            <span>{`Node limit ${graphQuery.data.node_limit}`}</span>
            <span>{graphQuery.data.capped ? "Capped yes" : "Capped no"}</span>
            <span>
              {`Navigation links ${graphQuery.data.navigation_links.length}`}
            </span>
            {graphQuery.data.diagnostics.map((diagnostic) => (
              <span key={diagnostic}>{`Diagnostic ${diagnostic}`}</span>
            ))}
            <ul>
              {graphQuery.data.edges.map((edge) => (
                <li key={edge.relationship_id}>
                  {`${edge.from_id} -> ${edge.to_id} (${edge.relationship_type}, ${edge.status})`}
                </li>
              ))}
            </ul>
            <GraphCanvas graph={graphQuery.data} />
          </div>
        ) : null}
      </section>
      <section>
        <h2>Proposals</h2>
        <label htmlFor="proposal-status">Proposal status</label>
        <select
          id="proposal-status"
          onChange={(event) => setProposalStatus(event.target.value)}
          value={proposalStatus}
        >
          <option value="">All statuses</option>
          <option value="drafted">Drafted</option>
          <option value="proposed">Proposed</option>
          <option value="approved">Approved</option>
          <option value="applied">Applied</option>
          <option value="rejected">Rejected</option>
          <option value="failed">Failed</option>
          <option value="obsolete">Obsolete</option>
        </select>
        <label htmlFor="proposal-kind">Proposal kind</label>
        <select
          id="proposal-kind"
          onChange={(event) => setProposalKind(event.target.value)}
          value={proposalKind}
        >
          <option value="">All kinds</option>
          <option value="candidate_assertion_promotion">
            Candidate assertion promotion
          </option>
          <option value="candidate_relationship_promotion">
            Candidate relationship promotion
          </option>
          <option value="candidate_area_promotion">Candidate area promotion</option>
          <option value="area_assignment">Area assignment</option>
          <option value="dispute_creation">Dispute creation</option>
          <option value="dispute_resolution">Dispute resolution</option>
          <option value="human_edit">Human edit</option>
          <option value="feedback_candidate">Feedback candidate</option>
          <option value="lifecycle_change">Lifecycle change</option>
        </select>
        {proposalsQuery.isError ? (
          <pre role="alert">{String(proposalsQuery.error)}</pre>
        ) : null}
        {proposalsQuery.data?.map((proposal) => (
          <article key={proposal.proposal_id}>
            <h3>{proposal.title}</h3>
            <span>{proposal.proposal_id}</span>
            <span>{`Kind ${proposal.kind}`}</span>
            <span>{`Status ${proposal.status}`}</span>
            <span>{`Created from ${proposal.created_from}`}</span>
            <span>{`Candidate ${proposal.candidate_id ?? "none"}`}</span>
            <span>{`Source ${proposal.source_id ?? "none"}`}</span>
            <span>{`Extraction ${proposal.extraction_id ?? "none"}`}</span>
            <span>{`Target object ${proposal.target.object_id}`}</span>
            <span>{`Target title ${proposal.target.object_title}`}</span>
            <span>{`Target type ${proposal.target.object_type}`}</span>
            <span>{`Target file ${proposal.target.file_path ?? "none"}`}</span>
            <span>{`New object ${proposal.target.new_object ? "yes" : "no"}`}</span>
            <span>{`Assertion ${proposal.target.assertion_id ?? "none"}`}</span>
            <span>{`Affected ${proposal.affected_ids.join(", ")}`}</span>
            <span>{`Evidence ${proposal.evidence_chunk_ids.join(", ")}`}</span>
            <span>{`Sensitivity ${proposal.sensitivity}`}</span>
            <span>{`Author ${proposal.author}`}</span>
            <span>{`Risk ${proposal.risk}`}</span>
            <span>{`Validation ${proposal.validation_result ?? "unknown"}`}</span>
            <span>{`Validation hash ${proposal.validation_hash ?? "none"}`}</span>
            {proposal.validation_errors.map((error) => (
              <span key={error}>{`Validation error ${error}`}</span>
            ))}
            <h4>Validation</h4>
            <pre>{proposal.validation}</pre>
            <h4>Reason</h4>
            <p>{proposal.reason}</p>
            <h4>Evidence</h4>
            <pre>{proposal.evidence}</pre>
            <h4>Before</h4>
            <pre>{proposal.before}</pre>
            <h4>After</h4>
            <pre>{proposal.after}</pre>
            <h4>Application</h4>
            <span>{`Result ${proposal.application?.result ?? "pending"}`}</span>
            <span>{`Actor ${proposal.application?.actor ?? "none"}`}</span>
            <span>{`Approver ${proposal.approver ?? "none"}`}</span>
            <span>{`Applied at ${proposal.application?.at ?? "none"}`}</span>
            <span>{`Commit ${proposal.application_commit ?? "none"}`}</span>
            <span>
              {`Commit subject ${proposal.application?.commit_subject ?? "none"}`}
            </span>
            {proposal.application?.error ? (
              <span>{`Error ${proposal.application.error}`}</span>
            ) : null}
            {proposal.status === "proposed" || proposal.status === "failed" ? (
              <>
                <button
                  onClick={() =>
                    approveProposalMutation.mutate(proposal.proposal_id)
                  }
                  type="button"
                >
                  Approve proposal
                </button>
                <button
                  onClick={() =>
                    rejectProposalMutation.mutate(proposal.proposal_id)
                  }
                  type="button"
                >
                  Reject proposal
                </button>
              </>
            ) : null}
          </article>
        ))}
      </section>
      <section>
        <h2>Direct edits</h2>
        <p>
          A direct Markdown edit becomes a Human Edit Proposal. An invalid edit is
          quarantined and the authoritative file is restored from Git HEAD.
        </p>
        <button
          disabled={scanEditsMutation.isPending}
          onClick={() => scanEditsMutation.mutate()}
          type="button"
        >
          Scan direct edits
        </button>
        {scanEditsMutation.isError ? (
          <pre role="alert">{String(scanEditsMutation.error)}</pre>
        ) : null}
        {scanEditsMutation.data ? (
          <div>
            <span>{`Observed ${scanEditsMutation.data.observed}`}</span>
            <span>{`Proposals ${scanEditsMutation.data.proposals.length}`}</span>
            <span>{`Quarantined ${scanEditsMutation.data.quarantined.length}`}</span>
          </div>
        ) : null}
      </section>
      <section>
        <h2>Quarantine</h2>
        {quarantineQuery.isError ? (
          <pre role="alert">{String(quarantineQuery.error)}</pre>
        ) : null}
        {quarantineQuery.data?.length === 0 ? <p>No quarantined edits</p> : null}
        {quarantineQuery.data?.map((record) => (
          <article key={record.quarantine_id}>
            <h3>{record.file_path}</h3>
            <span>{record.quarantine_id}</span>
            <span>{`Object ${record.object_id}`}</span>
            <span>{`Type ${record.object_type}`}</span>
            <span>{`Quarantined at ${record.created_at}`}</span>
            <span>{`Restored from ${record.restored_from_commit ?? "none"}`}</span>
            <span>{`Content hash ${record.content_sha256}`}</span>
            {record.errors.map((error) => (
              <span key={`${error.rule}-${error.message}`}>
                {`${error.rule}: ${error.message}`}
              </span>
            ))}
            <h4>Recovery guidance</h4>
            <p>{record.guidance}</p>
          </article>
        ))}
      </section>
      <section>
        <h2>Canonical assertions</h2>
        {assertionsQuery.data?.map((assertion) => (
          <article key={assertion.assertion_id}>
            <span>{assertion.assertion_id}</span>
            <span>{`Page ${assertion.page_id}`}</span>
            <span>{`Candidate ${assertion.candidate_id ?? "none"}`}</span>
            <span>{`Status ${assertion.status}`}</span>
            <span>{`Evidence ${assertion.evidence_chunk_ids.join(", ")}`}</span>
            <p>{assertion.text}</p>
          </article>
        ))}
      </section>
    </main>
  );
}
