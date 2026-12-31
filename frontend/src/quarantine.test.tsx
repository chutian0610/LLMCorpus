import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import App from "./App";

const quarantineRecord = {
  quarantine_id: "quarantine_01EXAMPLEULID0000000000",
  file_path: "wiki/page_01EXAMPLEULID0000000000.md",
  object_id: "page_01EXAMPLEULID0000000000",
  object_type: "wiki_page",
  created_at: "2026-12-15T00:00:00Z",
  errors: [
    {
      rule: "broken_reference",
      message: "the source src_missing does not exist",
    },
  ],
  content_sha256:
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  restored_from_commit:
    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
  guidance:
    "The edit was quarantined in the runtime home and the authoritative file was restored from Git HEAD.",
};

function envelope(data: unknown) {
  return new Response(JSON.stringify({ data, error: null }), { status: 200 });
}

function renderApp() {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <App />
    </QueryClientProvider>,
  );
}

describe("quarantine review", () => {
  it("shows the quarantined edit with its errors and recovery guidance", async () => {
    const statusResponse = envelope({
      schema_version: 5,
      daemon_id: "default",
      index_ready: true,
    });
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/api/v1/setup/status"))
        return new Response(JSON.stringify({ data: null, error: null }), {
          status: 401,
        });
      if (url.startsWith("/api/v1/quarantine")) {
        return envelope([quarantineRecord]);
      }
      if (url.startsWith("/api/v1/proposals")) return envelope([]);
      if (url.endsWith("/api/v1/assertions")) return envelope([]);
      if (url.endsWith("/api/v1/sources")) return envelope([]);
      return statusResponse;
    });
    vi.stubGlobal("fetch", fetchMock);

    renderApp();
    await userEvent.type(await screen.findByLabelText("Bearer token"), "local-secret");
    await userEvent.click(screen.getByRole("button", { name: "Connect" }));

    expect(await screen.findByText("Quarantine")).toBeVisible();
    expect(
      screen.getByText("wiki/page_01EXAMPLEULID0000000000.md"),
    ).toBeVisible();
    expect(
      screen.getByText(
        "broken_reference: the source src_missing does not exist",
      ),
    ).toBeVisible();
    expect(
      screen.getByText(
        "The edit was quarantined in the runtime home and the authoritative file was restored from Git HEAD.",
      ),
    ).toBeVisible();
  });

  it("scans the working tree for direct edits", async () => {
    const statusResponse = envelope({
      schema_version: 5,
      daemon_id: "default",
      index_ready: true,
    });
    const scanResponse = envelope({
      observed: 1,
      proposals: [
        {
          file_path: "wiki/page_01EXAMPLEULID0000000000.md",
          object_id: "page_01EXAMPLEULID0000000000",
          object_type: "wiki_page",
          state: "proposal",
          proposal_id: "proposal_01EXAMPLEULID0000000000",
          quarantine_id: null,
          errors: [],
        },
      ],
      quarantined: [],
      unchanged: [],
    });
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/api/v1/edits/scan")) return scanResponse;
      if (url.startsWith("/api/v1/quarantine")) return envelope([]);
      if (url.startsWith("/api/v1/proposals")) return envelope([]);
      if (url.endsWith("/api/v1/assertions")) return envelope([]);
      if (url.endsWith("/api/v1/sources")) return envelope([]);
      return statusResponse;
    });
    vi.stubGlobal("fetch", fetchMock);

    renderApp();
    await userEvent.type(await screen.findByLabelText("Bearer token"), "local-secret");
    await userEvent.click(screen.getByRole("button", { name: "Connect" }));

    await userEvent.click(
      screen.getByRole("button", { name: "Scan direct edits" }),
    );
    expect(await screen.findByText("Observed 1")).toBeVisible();
    expect(
      fetchMock.mock.calls.some((call) =>
        String(call[0]).includes("/api/v1/edits/scan"),
      ),
    ).toBe(true);
  });
});
