import { QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { api } from "../../api/api";
import type { Endpoint, EndpointInventory } from "../../api/endpointTypes";
import { createAppRouter } from "../../app/router";
import { createQueryClient } from "../../app/queryClient";

beforeEach(() => {
  vi.spyOn(api, "projects").mockResolvedValue([{
    id: 7, name: "Accounts project", path: "/workspace/accounts",
    reviewCount: 0, openFindings: 0, resolvedFindings: 0, lastActivity: "",
  }]);
});
afterEach(() => vi.restoreAllMocks());

test("opens a project inventory, filters methods, and refreshes it when reopened", async () => {
  const location = { file: "src/routes.rs", line: 12 };
  const endpoint: Endpoint = {
    method: "GET", path: "/api/account", handler: "account", registration: location,
    source: location, description: "Account details", code: "async fn account() {}",
    request: [], validation: [], authorization: [], middleware: [], errors: [],
    protection: "authenticated",
    responses: [{ status: 200, evidence: "explicit", body: "JSON Account", message: null, source: location }],
  };
  const load = vi.spyOn(api, "projectEndpoints").mockResolvedValue({
    registered: [
      endpoint,
      { ...endpoint, method: "POST", protection: "public" },
      { ...endpoint, path: "/api/status", protection: "unknown" },
    ], unregistered: [{ ...endpoint, method: "POST", path: "/draft" }],
    diagnostics: [], files: 1, languages: ["Rust"], unsupported_languages: [], status: "ready",
  });
  const client = createQueryClient();
  const mount = () => render(<QueryClientProvider client={client}><RouterProvider router={createAppRouter(client, createMemoryHistory({
    initialEntries: ["/endpoints?project=7"],
  }))} /></QueryClientProvider>);
  const view = mount();
  try {
    const explorer = await screen.findByRole("complementary", { name: "Endpoint explorer" });
    expect(await screen.findByRole("heading", { name: "Accounts project" })).toBeTruthy();
    expect(screen.getByText("/workspace/accounts")).toBeTruthy();
    expect(screen.queryByRole("link", { name: "Projects" })).toBeNull();
    const tree = within(explorer);
    const expandAccount = await tree.findByRole("button", { name: "Expand account" });
    expect(tree.queryByRole("button", { name: /GET/ })).toBeNull();
    expect(tree.getByRole("img", { name: "Mixed protection" })).toBeTruthy();
    expect(tree.getByRole("img", { name: "Protection unknown" })).toBeTruthy();
    fireEvent.click(expandAccount);
    expect(within(tree.getByRole("button", { name: /GET/ })).getByRole("img", { name: "Rust" })).toBeTruthy();
    expect(tree.getByRole("img", { name: "Protected · authentication required" })).toBeTruthy();
    expect(tree.getByRole("img", { name: "Public" })).toBeTruthy();
    fireEvent.click(tree.getByRole("button", { name: "Collapse account" }));
    expect(tree.queryByRole("button", { name: /POST/ })).toBeNull();
    fireEvent.click(tree.getByRole("button", { name: "account" }));
    fireEvent.click(within(screen.getByRole("main")).getByRole("button", { name: /GET.*account/ }));
    expect(screen.getByText("Account details")).toBeTruthy();
    expect(screen.getByRole("heading", { name: "Success responses" }).parentElement?.textContent).toContain("JSON Account");
    await waitFor(() => {
      const source = screen.getByRole("heading", { name: "Handler source" }).parentElement;
      expect(source?.querySelector("code span[style]")).toBeTruthy();
      expect(source?.querySelector("pre")?.textContent).toBe(endpoint.code);
    });

    fireEvent.change(screen.getByLabelText("Response status"), { target: { value: "404" } });
    expect(screen.getByText("0 matching endpoints")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Response status"), { target: { value: "" } });
    fireEvent.change(screen.getByLabelText("Inventory"), { target: { value: "unregistered" } });
    expect(within(explorer).getByRole("button", { name: "draft" })).toBeTruthy();

    expect(load).toHaveBeenCalledTimes(1);
    expect(load.mock.calls[0]?.[0]).toBe(7);
    view.unmount();
    mount();
    await waitFor(() => expect(load).toHaveBeenCalledTimes(2));
  } finally {
    load.mockRestore();
    client.clear();
  }
});


test.each([
  ["unsupported_language", [], ["Go"], /Unsupported language: Go/],
  ["no_endpoints", ["TypeScript"], [], /No endpoints found in TypeScript source/],
  ["no_source_files", [], [], /No recognized source files found/],
] satisfies [EndpointInventory["status"], string[], string[], RegExp][])(
  "displays the index status %s",
  async (status, languages, unsupported_languages, message) => {
    const load = vi.spyOn(api, "projectEndpoints").mockResolvedValue({
      registered: [], unregistered: [], diagnostics: [], files: languages.length,
      status, languages, unsupported_languages,
    });
    const client = createQueryClient();
    const router = createAppRouter(client, createMemoryHistory({ initialEntries: ["/endpoints?project=7"] }));
    const view = render(<QueryClientProvider client={client}><RouterProvider router={router} /></QueryClientProvider>);
    try {
      expect(await screen.findByText(message)).toBeTruthy();
    } finally {
      view.unmount();
      load.mockRestore();
      client.clear();
    }
  },
);
