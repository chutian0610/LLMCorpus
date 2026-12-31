import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import App from "./App";

const rawId = "raw_01EXAMPLEULID0000000000";

function envelope(data: unknown) {
  return new Response(JSON.stringify({ data, error: null }), { status: 200 });
}

describe("raw residency and synchronization", () => {
  it("shows residency and runs a sync request", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith("/api/v1/setup/status"))
        return new Response(JSON.stringify({ data: null, error: null }), {
          status: 401,
        });
      if (url === "/api/v1/status") return envelope({ schema_version: 1, daemon_id: "test", index_ready: true });
      if (url === "/api/v1/raws") {
        return envelope([
          {
            raw_id: rawId,
            original_filename: "example.md",
            upload_state: "uploaded",
            lifecycle: "active",
            deduplication_state: "canonical",
            content_sha256: "a".repeat(64),
            residency: {
              raw_id: rawId,
              local_resident: true,
              remote_available: true,
              restore_requested: null,
              device_id: "device_01EXAMPLEULID0000000000",
              sync_state: "resident",
              last_sync_error: null,
            },
          },
        ]);
      }
      if (url === "/api/v1/sync/status") {
        return envelope({
          state: "diverged",
          local_head: "local",
          remote_head: "remote",
          ahead_count: 1,
          behind_count: 2,
          divergent_paths: ["raw/example.yaml"],
          backup_branch: "llmcorpus/divergence/local",
          last_error: null,
        });
      }
      if (url === `/api/v1/raws/${rawId}/lifecycle`) {
        expect(init?.method).toBe("POST");
        expect(JSON.parse(String(init?.body)).action).toBe("set");
        return envelope({ raw_id: rawId, sync_state: "archive_pending" });
      }
      if (url === "/api/v1/sync/run") {
        expect(init?.method).toBe("POST");
        return envelope({ state: "fast_forwarded", ahead_count: 0, behind_count: 2, divergent_paths: [] });
      }
      return envelope([]);
    });
    vi.stubGlobal("fetch", fetchMock);

    render(
      <QueryClientProvider client={new QueryClient()}>
        <App />
      </QueryClientProvider>,
    );
    await userEvent.type(await screen.findByLabelText("Bearer token"), "token");
    await userEvent.click(screen.getByRole("button", { name: "Connect" }));
    expect(await screen.findByText("Git sync diverged")).toBeInTheDocument();
    expect(screen.getByText("resident")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: `Archive ${rawId}` }));
    await userEvent.click(screen.getByRole("button", { name: "Run Git sync" }));
    await waitFor(() => {
      expect(fetchMock).toHaveBeenCalledWith(
        "/api/v1/sync/run",
        expect.objectContaining({ method: "POST" }),
      );
    });
  });
});
