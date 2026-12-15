import { useQuery } from "@tanstack/react-query";
import { FormEvent, useState } from "react";

import "./styles.css";

type Status = {
  schema_version: number;
  daemon_id: string;
  runtime_home: string;
  index_ready: boolean;
};

type ApiEnvelope = {
  data: Status | null;
  error: { code: string; message: string } | null;
};

export default function App() {
  const [token, setToken] = useState("");
  const [submittedToken, setSubmittedToken] = useState("");
  const statusQuery = useQuery({
    enabled: submittedToken.length > 0,
    queryFn: async (): Promise<ApiEnvelope> => {
      const response = await fetch("/api/v1/status", {
        headers: { Authorization: `Bearer ${submittedToken}` },
      });
      const payload: ApiEnvelope = await response.json();
      if (!response.ok || payload.error) {
        throw new Error(payload.error?.message ?? "Authentication failed");
      }
      return payload;
    },
    queryKey: ["status", submittedToken],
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
    </main>
  );
}
