import { useQuery } from "@tanstack/react-query";
import { FormEvent, useState } from "react";

import "./styles.css";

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

type CandidateRelationship = {
  candidate_relationship_id: string;
  from_page_id: string | null;
  to_page_id: string | null;
  from_page_title: string;
  to_page_title: string;
  relation_type: string;
  confidence: number;
  citations: CitationReference[];
  extraction_record_id: string;
  lifecycle_status: string;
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
  candidate_relationships: CandidateRelationship[];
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

type ApiEnvelope<T> = {
  data: T | null;
  error: { code: string; message: string } | null;
};

async function fetchEnvelope<T>(
  path: string,
  token: string,
): Promise<ApiEnvelope<T>> {
  const response = await fetch(path, {
    headers: { Authorization: `Bearer ${token}` },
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

  function connect(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSubmittedToken(token);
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
        {rawsQuery.data?.map((raw) => (
          <article key={raw.raw_id}>
            <span>{raw.raw_id}</span>
            <span>{raw.original_filename}</span>
            <span>{raw.upload_state}</span>
            <span>{raw.lifecycle}</span>
            <span>{raw.deduplication_state}</span>
            <span>{raw.content_sha256}</span>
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
    </main>
  );
}
