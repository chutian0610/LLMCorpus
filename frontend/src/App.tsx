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
    </main>
  );
}
