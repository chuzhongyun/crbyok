import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { verifyTestInstance } from "./verifiedScope";
import { PluginMarketplacePanel } from "../../src/features/extensions/MarketplacePanel";
import type { RemotePluginItem } from "../../src/api/generated";
import { ExtensionsPage } from "../../src/features/extensions/ExtensionsPage";
import { PageActionsTarget } from "../../src/shell/PageActions";
import { MessageProvider } from "../../src/ui/MessageProvider";
import { TooltipProvider } from "../../src/ui/Tooltip";

const VerifiedScope = verifyTestInstance("test-extensions-concurrency");

vi.mock("../../src/shell/layout/PageContent", () => ({
  PageContent: ({ sections }: { sections: Array<{ key: string; content: React.ReactNode }> }) => (
    <div>
      {sections.map((section) => (
        <div key={section.key}>{section.content}</div>
      ))}
    </div>
  ),
}));

type Deferred<T> = {
  promise: Promise<T>;
  resolve: (value: T) => void;
};

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

function renderExtensionsPage(fetchMock: ReturnType<typeof vi.fn>) {
  vi.stubGlobal("fetch", fetchMock);
  const left = document.createElement("div");
  const right = document.createElement("div");
  document.body.append(left, right);

  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  const utils = render(
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <VerifiedScope>
          <TooltipProvider>
            <PageActionsTarget.Provider value={{ left, right, setHidden: () => {} }}>
              <ExtensionsPage />
              <MessageProvider />
            </PageActionsTarget.Provider>
          </TooltipProvider>
        </VerifiedScope>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return {
    ...utils,
    cleanupTargets: () => {
      left.remove();
      right.remove();
    },
  };
}

describe("ExtensionsPage concurrent install/update/uninstall", () => {
  const cleanups: Array<() => void> = [];

  afterEach(() => {
    for (const fn of cleanups.splice(0)) fn();
    vi.unstubAllGlobals();
  });

  it("shows the built-in Agent authors and keeps other plugin subtitles unchanged", async () => {
    const agents = ["dev.crbyok.codex-plan", "dev.crbyok.antigravity-acp"];
    const items = [...agents, "demo.other"].map((id) => ({
      id, name: id.split(".").at(-1), source: "builtin", author: "CR BYOK",
      enabled: true, providers: [], resources: [], kind: "native", version: "1.0.0",
    }));
    const view = renderExtensionsPage(vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/api/v2/plugins")) return Response.json({ items });
      if (url.endsWith("/plugins/runtime")) return Response.json({ state: "ready" });
      return Response.json({ items: [], errors: [], updateCheckInterval: "manual" });
    }));
    cleanups.push(view.cleanupTargets);
    for (const id of agents) {
      expect(await screen.findByTitle(id)).toHaveTextContent("CR BYOK");
      expect(screen.queryByText(id)).toBeNull();
    }
    expect(screen.getByText("demo.other")).toBeVisible();
  });

  it("filters GitHub providers, searches beyond the first batch and requires trust", async () => {
    const install = vi.fn().mockResolvedValue(true);
    const items: RemotePluginItem[] = Array.from({ length: 38 }, (_, n) => ({
      source: "community", kind: "opencode", status: "not_installed", providers: [],
      id: `community.demo-${n}`, name: `Sample ${n}`, packageName: `@org/demo-${n}`,
      downloadUrl: `github:alice/project-${n}`, registryUrl: `https://github.com/alice/project-${n}`,
    }));
    render(<TooltipProvider><PluginMarketplacePanel
      catalog={{ items, errors: [] }} installedPlugins={[]} loading={false}
      activeTasksByPluginId={new Map()} progressByTaskId={new Map()} directTasks={[]}
      onInstallItem={install} onDirectInstall={vi.fn()} onOpenPlugin={vi.fn()} onOpenSettings={vi.fn()}
    /></TooltipProvider>);
    fireEvent.click(screen.getByRole("button", { name: "GitHub 插件 (38)" }));
    expect(screen.queryByText("Sample 37")).not.toBeInTheDocument();
    fireEvent.change(screen.getByPlaceholderText(/搜索插件、供应商/), { target: { value: "alice/project-37" } });
    expect(screen.getByText("Sample 37")).toBeInTheDocument();
    fireEvent.click(screen.getAllByRole("button", { name: "安装" }).at(-1)!);
    expect(install).not.toHaveBeenCalled();
    expect(await screen.findByText(/alice\/project-37，未经审核/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "信任并安装" }));
    expect(install).toHaveBeenCalledWith(items[37]);
  });

  it("allows installing multiple marketplace plugins concurrently with independent task progress", async () => {
    const gateA = deferred<Response>();
    const gateB = deferred<Response>();
    const installRequests: Array<{ id?: string; taskId?: string }> = [];

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/api/v2/plugins/runtime")) {
        return new Response(JSON.stringify({ state: "ready", version: "2.0.0" }), { status: 200 });
      }
      if (url.includes("/api/v2/settings/plugin-registries")) {
        return new Response(
          JSON.stringify({
            communityEnabled: true,
            communityRegistryUrl: "https://example.com/registry.json",
            customRegistryUrls: [],
            updateCheckInterval: "manual",
          }),
          { status: 200 },
        );
      }
      if (url.includes("/api/v2/plugins/registry/install/status")) {
        return new Response(
          JSON.stringify({
            items: installRequests.map((req, index) => ({
              taskId: req.taskId ?? "",
              targetId: req.id ?? "",
              name: req.id ?? "",
              phase: index === 0 ? "downloading" : "queued",
              downloadedBytes: index === 0 ? 1024 : 0,
              totalBytes: index === 0 ? 4096 : null,
            })),
          }),
          { status: 200 },
        );
      }
      if (url.includes("/api/v2/plugins/registry/install") && init?.method === "POST") {
        const body = JSON.parse(String(init.body)) as { id?: string; taskId?: string };
        installRequests.push(body);
        if (body.id === "demo.alpha") return gateA.promise;
        return gateB.promise;
      }
      if (url.includes("/api/v2/plugins/registry")) {
        return new Response(
          JSON.stringify({
            items: [
              {
                id: "demo.alpha",
                name: "Alpha Plugin",
                source: "custom",
                kind: "native",
                version: "1.0.0",
                status: "not_installed",
                providers: ["alpha"],
                downloadUrl: "https://example.com/alpha.zip",
                registryUrl: "https://example.com/custom.json",
              },
              {
                id: "demo.beta",
                name: "Beta Plugin",
                source: "custom",
                kind: "native",
                version: "1.0.0",
                status: "not_installed",
                providers: ["beta"],
                downloadUrl: "https://example.com/beta.zip",
                registryUrl: "https://example.com/custom.json",
              },
            ],
            errors: [],
          }),
          { status: 200 },
        );
      }
      if (url.endsWith("/api/v2/plugins")) {
        return new Response(JSON.stringify({ items: [] }), { status: 200 });
      }
      return new Response("{}", { status: 404 });
    });

    const view = renderExtensionsPage(fetchMock);
    cleanups.push(view.cleanupTargets);

    fireEvent.click(await screen.findByRole("button", { name: "插件市场" }));
    expect(await screen.findByText("Alpha Plugin")).toBeInTheDocument();
    expect(screen.getByText("Beta Plugin")).toBeInTheDocument();

    // Click Install on Alpha -> Beta's Install button MUST remain enabled and clickable!
    const installButtons = screen.getAllByRole("button", { name: "安装" });
    // index 0 is the direct-install button (disabled when empty), index 1 = Alpha, index 2 = Beta
    fireEvent.click(installButtons[1]);
    await waitFor(() => {
      expect(installRequests).toHaveLength(1);
    });
    expect(installRequests[0].id).toBe("demo.alpha");
    expect(installRequests[0].taskId).toBeTruthy();

    // Beta is NOT blocked while Alpha is still downloading
    expect(installButtons[2]).not.toBeDisabled();
    fireEvent.click(installButtons[2]);
    await waitFor(() => {
      expect(installRequests).toHaveLength(2);
    });
    expect(installRequests[1].id).toBe("demo.beta");
    expect(installRequests[1].taskId).not.toBe(installRequests[0].taskId);

    // Multi-task banner shows 2 concurrent tasks
    expect(await screen.findByText("正在并行处理 2 个插件任务")).toBeInTheDocument();

    // Finish both tasks
    gateA.resolve(
      new Response(
        JSON.stringify({
          pluginId: "demo.alpha",
          name: "Alpha Plugin",
          version: "1.0.0",
          kind: "native",
          source: "custom",
        }),
        { status: 200 },
      ),
    );
    gateB.resolve(
      new Response(
        JSON.stringify({
          pluginId: "demo.beta",
          name: "Beta Plugin",
          version: "1.0.0",
          kind: "native",
          source: "custom",
        }),
        { status: 200 },
      ),
    );

    await waitFor(() => {
      expect(screen.queryByText("正在并行处理 2 个插件任务")).not.toBeInTheDocument();
    });
  });

  it("dispatches batch updates concurrently and allows non-blocking parallel uninstalls", async () => {
    const updateA = deferred<Response>();
    const updateB = deferred<Response>();
    const uninstallA = deferred<Response>();
    const uninstallB = deferred<Response>();
    const startedUpdates: string[] = [];
    const startedUninstalls: string[] = [];

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/api/v2/plugins/runtime")) {
        return new Response(JSON.stringify({ state: "ready", version: "2.0.0" }), { status: 200 });
      }
      if (url.includes("/api/v2/settings/plugin-registries")) {
        return new Response(
          JSON.stringify({
            communityEnabled: true,
            communityRegistryUrl: "https://example.com/registry.json",
            customRegistryUrls: [],
            updateCheckInterval: "6h",
          }),
          { status: 200 },
        );
      }
      if (url.includes("/api/v2/plugins/registry/install/status")) {
        return new Response(JSON.stringify({ items: [] }), { status: 200 });
      }
      if (url.includes("/api/v2/plugins/registry/install") && init?.method === "POST") {
        const body = JSON.parse(String(init.body)) as { id: string };
        startedUpdates.push(body.id);
        return body.id === "demo.alpha" ? updateA.promise : updateB.promise;
      }
      if (url.includes("/api/v2/plugins/installed/") && init?.method === "DELETE") {
        if (url.endsWith("/demo.alpha")) {
          startedUninstalls.push("demo.alpha");
          return uninstallA.promise;
        }
        startedUninstalls.push("demo.beta");
        return uninstallB.promise;
      }
      if (url.includes("/api/v2/plugins/registry")) {
        return new Response(
          JSON.stringify({
            items: [
              {
                id: "demo.alpha",
                name: "Alpha Plugin",
                source: "custom",
                kind: "native",
                version: "2.0.0",
                installedVersion: "1.0.0",
                status: "update_available",
                providers: ["alpha"],
                downloadUrl: "https://example.com/alpha.zip",
                registryUrl: "https://example.com/custom.json",
              },
              {
                id: "demo.beta",
                name: "Beta Plugin",
                source: "custom",
                kind: "native",
                version: "2.0.0",
                installedVersion: "1.0.0",
                status: "update_available",
                providers: ["beta"],
                downloadUrl: "https://example.com/beta.zip",
                registryUrl: "https://example.com/custom.json",
              },
            ],
            errors: [],
          }),
          { status: 200 },
        );
      }
      if (url.endsWith("/api/v2/plugins")) {
        return new Response(
          JSON.stringify({
            items: [
              {
                id: "demo.alpha",
                name: "Alpha Plugin",
                defaultName: "Alpha Plugin",
                enabled: true,
                enabledClients: ["cursor"],
                version: "1.0.0",
                icon: "",
                kind: "native",
                source: "custom",
                canUninstall: true,
                loadError: "broken",
                providers: [],
                resources: [],
              },
              {
                id: "demo.beta",
                name: "Beta Plugin",
                defaultName: "Beta Plugin",
                enabled: true,
                enabledClients: ["cursor"],
                version: "1.0.0",
                icon: "",
                kind: "native",
                source: "custom",
                canUninstall: true,
                loadError: "broken",
                providers: [],
                resources: [],
              },
            ],
          }),
          { status: 200 },
        );
      }
      return new Response("{}", { status: 404 });
    });

    const view = renderExtensionsPage(fetchMock);
    cleanups.push(view.cleanupTargets);

    // 1. Batch update launches both requests concurrently without waiting for the first
    const updateAllBtn = await screen.findByRole("button", { name: "全部更新 (2)" });
    fireEvent.click(updateAllBtn);
    await waitFor(() => {
      expect(startedUpdates).toEqual(["demo.alpha", "demo.beta"]);
    });

    updateA.resolve(
      new Response(
        JSON.stringify({
          pluginId: "demo.alpha",
          name: "Alpha Plugin",
          version: "2.0.0",
          kind: "native",
          source: "custom",
        }),
        { status: 200 },
      ),
    );
    updateB.resolve(
      new Response(
        JSON.stringify({
          pluginId: "demo.beta",
          name: "Beta Plugin",
          version: "2.0.0",
          kind: "native",
          source: "custom",
        }),
        { status: 200 },
      ),
    );
    await waitFor(() => {
      expect(screen.queryByText("正在并行处理 2 个插件任务")).not.toBeInTheDocument();
    });

    // 2. Confirming uninstall on Alpha immediately closes dialog and lets Beta uninstall concurrently
    const uninstallButtons = screen.getAllByRole("button", { name: "卸载插件" });
    fireEvent.click(uninstallButtons[0]);
    fireEvent.click(await screen.findByRole("button", { name: "卸载" }));
    await waitFor(() => {
      expect(startedUninstalls).toEqual(["demo.alpha"]);
      expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    });

    // Beta's uninstall button is still enabled while Alpha is uninstalling
    const remainingUninstallBtn = screen.getByRole("button", { name: "卸载插件" });
    expect(remainingUninstallBtn).not.toBeDisabled();
    fireEvent.click(remainingUninstallBtn);
    fireEvent.click(await screen.findByRole("button", { name: "卸载" }));
    await waitFor(() => {
      expect(startedUninstalls).toEqual(["demo.alpha", "demo.beta"]);
    });

    uninstallA.resolve(new Response(null, { status: 204 }));
    uninstallB.resolve(new Response(null, { status: 204 }));
    await waitFor(() => {
      expect(screen.queryByText("正在并行处理 2 个插件任务")).not.toBeInTheDocument();
    });
  });
});
