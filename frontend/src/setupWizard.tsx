import { FormEvent, useState } from "react";

export type SetupStatus = {
  bound: boolean;
  daemon_state: string;
  default_model_endpoint: string;
};

export type SetupOutcome = {
  path: string;
  runtime_home: string;
  token: string;
};

type Inspection = {
  path: string;
  exists: boolean;
  initialized: boolean;
  inside_git_work_tree: boolean;
  writable: boolean;
};

type Props = {
  token: string;
  status: SetupStatus | null;
  onReady: (outcome: SetupOutcome) => void;
};

async function request<T>(
  url: string,
  init?: RequestInit,
): Promise<T> {
  const response = await fetch(url, init);
  const payload = await response.json().catch(() => null);
  if (!response.ok || payload?.error) {
    throw new Error(payload?.error?.message ?? "The request failed");
  }
  return payload.data as T;
}

export function SetupWizard({ token, status, onReady }: Props) {
  const [path, setPath] = useState("");
  const [modelEndpoint, setModelEndpoint] = useState(
    status?.default_model_endpoint ?? "http://127.0.0.1:11434/v1",
  );
  const [inspection, setInspection] = useState<Inspection | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function inspectRepository(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setFailure(null);
    try {
      const data = await request<Inspection>(
        `/api/v1/setup/inspect?path=${encodeURIComponent(path.trim())}`,
      );
      setInspection(data);
    } catch (error) {
      setInspection(null);
      setFailure(String(error));
    }
  }

  async function run(action: "create" | "open") {
    setFailure(null);
    setBusy(true);
    try {
      const data = await request<SetupOutcome>("/api/v1/setup/knowledge-bases", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          Authorization: `Bearer ${token}`,
        },
        body: JSON.stringify({
          action,
          path: path.trim(),
          model_endpoint: modelEndpoint.trim(),
        }),
      });
      onReady(data);
    } catch (error) {
      setFailure(String(error));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section>
      <h2>Create or open a knowledge base</h2>
      <p>
        The knowledge base holds your Markdown evidence and the audited knowledge
        the daemon derives from it. It lives in a Git work tree so that every
        change keeps its history.
      </p>
      <form onSubmit={inspectRepository}>
        <label htmlFor="setup-path">Knowledge base path</label>
        <input
          id="setup-path"
          autoComplete="off"
          onChange={(event) => setPath(event.target.value)}
          placeholder="/Users/you/knowledge"
          type="text"
          value={path}
        />
        <button type="submit">Check path</button>
      </form>
      {inspection ? (
        <pre>
          <span>{`Path ${inspection.path}`}</span>
          <span>{`Directory ${inspection.exists ? "exists" : "will be created"}`}</span>
          <span>
            {`Git work tree ${
              inspection.inside_git_work_tree ? "present" : "will be initialized"
            }`}
          </span>
          <span>
            {`Knowledge base ${
              inspection.initialized ? "already initialized" : "not initialized yet"
            }`}
          </span>
          <span>{`Writable ${inspection.writable ? "yes" : "no"}`}</span>
        </pre>
      ) : null}
      <form onSubmit={(event) => event.preventDefault()}>
        <label htmlFor="setup-model">Local model endpoint</label>
        <input
          id="setup-model"
          autoComplete="off"
          onChange={(event) => setModelEndpoint(event.target.value)}
          type="text"
          value={modelEndpoint}
        />
        <button
          disabled={busy || path.trim().length === 0}
          onClick={() => run("create")}
          type="button"
        >
          Create knowledge base
        </button>
        <button
          disabled={busy || path.trim().length === 0}
          onClick={() => run("open")}
          type="button"
        >
          Open existing knowledge base
        </button>
      </form>
      {failure ? <pre role="alert">{failure}</pre> : null}
      {status ? (
        <pre>
          <span>{`Daemon state ${status.daemon_state}`}</span>
        </pre>
      ) : null}
    </section>
  );
}
