import { afterEach, beforeEach, expect, it, vi } from "vitest";

const { invoke, listeners } = vi.hoisted(() => ({
  invoke: vi.fn(),
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
}));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (event: string, receive: (event: { payload: unknown }) => void) => {
    listeners.set(event, receive);
  },
}));

const ready = { status: "ready", baseUrl: "http://localhost:3000", controlToken: "test-token" };
const event = (name: string, payload: unknown) => listeners.get("byok://backend-" + name)!({ payload });
const start = async () => {
  const api = await import("../../src/api/session");
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("backend_status"));
  return api;
};

beforeEach(() => {
  vi.resetModules();
  listeners.clear();
  invoke.mockReset();
});
afterEach(() => vi.unstubAllGlobals());

it("ignores late snapshots and duplicate events, and does not queue writes during verification", async () => {
  let resolve!: (value: unknown) => void;
  invoke.mockReturnValueOnce(new Promise(done => { resolve = done; }));
  const api = await start();
  const fetch = vi.fn();
  vi.stubGlobal("fetch", fetch);
  const { controlApi, fetchControlResource } = await import("../../src/api/client");
  expect(api.hasSession()).toBe(false);
  await expect(controlApi.modelsList()).rejects.toThrow();
  event("ready", ready);
  const epoch = api.connectionEpoch();
  resolve({ status: "starting" });
  await Promise.resolve();
  event("ready", ready);
  expect(api.connectionEpoch()).toBe(epoch);
  expect(api.connectionState().kind).toBe("verifying");
  await expect(controlApi.modelsDelete("m", "v1")).rejects.toThrow();
  await expect(fetchControlResource("/__byok-api__/api/v2/import", { method: "POST" })).rejects.toThrow();
  api.finishProbe(epoch, "ready", "one");
  api.beginWake();
  await expect(controlApi.modelsDelete("m", "v1")).rejects.toThrow();
  api.finishProbe(epoch, "ready", "one");
  await expect(fetchControlResource("http://localhost:4000/__byok-api__/api/v2/file")).rejects.toThrow();
  expect(fetch).not.toHaveBeenCalled();
});

it("only restarts on explicit startup failure, coalesces clicks and recovers after an IPC error", async () => {
  invoke.mockResolvedValueOnce({ status: "failed", message: "private-error" });
  const api = await start();
  expect(api.connectionState()).toEqual({ kind: "failed" });
  invoke.mockRejectedValueOnce(new Error("IPC"));
  await Promise.all([api.retryConnection(), api.retryConnection()]);
  expect(api.connectionState().kind).toBe("unavailable");
  invoke.mockResolvedValueOnce(ready);
  await api.retryConnection();
  expect(api.connectionState().kind).toBe("verifying");
  expect(invoke.mock.calls.flat()).toEqual(["backend_status", "retry_backend", "backend_status"]);
  event("failed", { status: "failed", message: "sensitive" });
  expect(api.hasSession()).toBe(false);
});

it("merges concurrent refreshes and discards a token and probe from the replaced session", async () => {
  invoke.mockResolvedValueOnce(ready);
  const api = await start();
  const epoch = api.connectionEpoch();
  api.finishProbe(epoch, "ready", "one");
  let resolve!: (token: string) => void;
  invoke.mockReturnValueOnce(new Promise(done => { resolve = done; }));
  const pending = Promise.allSettled([api.refreshControlSession(epoch, ready.controlToken), api.refreshControlSession(epoch, ready.controlToken)]);
  expect(invoke).toHaveBeenCalledTimes(2);
  event("ready", { ...ready, baseUrl: "http://localhost:4000", controlToken: "new" });
  resolve("obsolete");
  api.finishProbe(epoch, "ready", "old");
  expect((await pending).map(result => result.status)).toEqual(["rejected", "rejected"]);
  expect(api.controlSession().token).toBe("new");
  expect(api.connectionState().kind).toBe("verifying");
});

it("discards an archive result when the instance changes while decoding it", async () => {
  invoke.mockResolvedValueOnce(ready);
  const api = await start();
  const epoch = api.connectionEpoch();
  api.finishProbe(epoch, "ready", "one");
  const { uploadPortableArchive } = await import("../../src/api/client");
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue({
    ok: true, status: 200,
    json: async () => {
      api.finishProbe(epoch, "ready", "two");
      return { imported: true };
    },
  }));
  await expect(uploadPortableArchive(new Blob())).rejects.toThrow("本地服务已更换");
});

it("renews an expired wake session once for simultaneous metadata and sidebar reads", async () => {
  invoke.mockResolvedValueOnce(ready).mockResolvedValueOnce("renewed");
  const api = await start();
  const epoch = api.connectionEpoch();
  api.finishProbe(epoch, "ready", "one", "ready");
  api.beginWake();
  const { controlApi } = await import("../../src/api/client");
  const fetch = vi.fn(async (url: string, options: RequestInit) => {
    const token = new Headers(options.headers).get("x-byok-token");
    if (token === ready.controlToken) return new Response(null, { status: 401 });
    expect(token).toBe("renewed");
    return Response.json(url.endsWith("/meta") ? { backend_instance_id: "one", history_state: "ready" } : { items: [] });
  });
  vi.stubGlobal("fetch", fetch);
  const [meta, clients] = await Promise.all([controlApi.meta(), controlApi.settingsSidebarClientsGet()]);
  expect(clients.items).toEqual([]);
  expect(fetch).toHaveBeenCalledTimes(4);
  expect(invoke.mock.calls.filter(([command]) => command === "refresh_control_session")).toHaveLength(1);
  expect(() => api.assertSession(epoch, false, true)).toThrow();
  api.finishProbe(epoch, "ready", meta.backend_instance_id, meta.history_state);
  expect(api.connectionEpoch()).toBe(epoch);
  expect(() => api.assertSession(epoch, false, true)).not.toThrow();
});
