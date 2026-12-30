import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { controlApi, ControlRequestError } from "../../src/api/client";
import { CONTROL_PROTOCOL_VERSION, CONTROL_SCHEMA_HASH } from "../../src/api/generated";
import { sessionMetaKey } from "../../src/api/keys";
import { ConnectedRegion } from "../../src/shell/ConnectedRegion";
import { ConnectionStatus } from "../../src/shell/ConnectionStatus";
import { assertSession, connectionEpoch, finishProbe } from "../../src/api/session";
import { ConnectionProvider } from "../../src/shell/ConnectionProvider";

const meta = {
  backend_instance_id: "one",
  history_state: "ready",
  control_protocol_version: CONTROL_PROTOCOL_VERSION,
  schema_hash: CONTROL_SCHEMA_HASH,
  product_version: "test",
  storage_layout: 1,
};

function mount() {
  finishProbe(connectionEpoch(), "rejected");
  const client = new QueryClient();
  render(
    <QueryClientProvider client={client}>
      <ConnectionProvider><ConnectionStatus /><ConnectedRegion controls><input aria-label="draft" /></ConnectedRegion></ConnectionProvider>
    </QueryClientProvider>,
  );
  return client;
}

afterEach(() => vi.restoreAllMocks());

it("recovers a failed initial loopback request without a click", async () => {
  vi.spyOn(controlApi, "meta").mockRejectedValueOnce(new TypeError("Failed to fetch")).mockResolvedValue(meta);
  mount();
  expect(await screen.findByLabelText("draft")).toBeVisible();
});

it("keeps drafts mounted across failed wake probes and checks the contract on recovery", async () => {
  const probe = vi.spyOn(controlApi, "meta").mockResolvedValue(meta);
  const client = mount();
  const input = await screen.findByLabelText("draft");
  fireEvent.change(input, { target: { value: "unsaved" } });
  probe.mockRejectedValue(new TypeError("Failed to fetch"));
  fireEvent(window, new Event("pageshow"));
  const key = sessionMetaKey(connectionEpoch());
  await waitFor(() => expect(client.getQueryState(key)?.status).toBe("error"));
  expect(screen.getByLabelText("draft")).toHaveValue("unsaved");
  probe.mockResolvedValue({ ...meta, schema_hash: "changed" });
  fireEvent(window, new Event("focus"));
  await waitFor(() => expect(screen.queryByLabelText("draft")).toBeNull());
  expect(client.getQueryData(key)).toMatchObject({ schema_hash: "changed" });
});

it("does not hide a rejected session behind cached data", async () => {
  const probe = vi.spyOn(controlApi, "meta").mockResolvedValue(meta);
  const client = mount();
  await screen.findByLabelText("draft");
  probe.mockRejectedValue(new ControlRequestError("denied", 403, "forbidden", null, null));
  await client.invalidateQueries({ queryKey: sessionMetaKey(connectionEpoch()) });
  expect(await screen.findByText("无法验证本地服务，请重试")).toBeVisible();
  expect(probe).toHaveBeenCalledTimes(2);
});

it("coalesces wake events, preserves drafts for 20 cycles and clears the old scope on replacement", async () => {
  const probe = vi.spyOn(controlApi, "meta").mockResolvedValue(meta);
  const client = mount();
  const input = await screen.findByLabelText("draft");
  fireEvent.change(input, { target: { value: "draft-a" } });
  const key = ["byok", "one", "models"];
  client.setQueryData(key, "old");
  for (let i = 0; i < 20; i++) {
    fireEvent(window, new PageTransitionEvent("pageshow", { persisted: true }));
    fireEvent(window, new Event("focus"));
    fireEvent(window, new Event("online"));
    await waitFor(() => expect(client.isFetching()).toBe(0));
    expect(input).toHaveValue("draft-a");
    expect(screen.getByLabelText("draft")).toBe(input);
  }
  expect(probe).toHaveBeenCalledTimes(21);
  probe.mockResolvedValue({ ...meta, backend_instance_id: "two" });
  fireEvent(window, new Event("focus"));
  await waitFor(() => expect(screen.getByLabelText("draft")).toHaveValue(""));
  expect(client.getQueryData(key)).toBeUndefined();
});

it("restores the same draft and write controls when the same backend recovers", async () => {
  const probe = vi.spyOn(controlApi, "meta").mockResolvedValue(meta);
  mount();
  const draft = await screen.findByLabelText("draft");
  fireEvent.change(draft, { target: { value: "local" } });
  probe.mockRejectedValueOnce(new TypeError("offline"));
  fireEvent(window, new Event("focus"));
  await waitFor(() => expect(draft).toBeDisabled());
  await waitFor(() => expect(draft).toBeEnabled());
  expect(screen.getByLabelText("draft")).toBe(draft);
  expect(draft).toHaveValue("local");
});

it("allows configuration reads but never queues writes during recovery", async () => {
  const probe = vi.spyOn(controlApi, "meta").mockResolvedValue({ ...meta, history_state: "recovering" });
  mount();
  const input = await screen.findByLabelText("draft");
  expect(input).toBeDisabled();
  expect(() => assertSession(connectionEpoch())).not.toThrow();
  expect(() => assertSession(connectionEpoch(), false, true)).toThrow();
  probe.mockResolvedValue(meta);
  await waitFor(() => expect(input).toBeEnabled());
  expect(() => assertSession(connectionEpoch(), false, true)).not.toThrow();
});

it("keeps the configuration read-only after a failed history check", async () => {
  vi.spyOn(controlApi, "meta").mockResolvedValue({ ...meta, history_state: "unavailable" });
  mount();
  expect(await screen.findByLabelText("draft")).toBeDisabled();
  expect(() => assertSession(connectionEpoch(), false, true)).toThrow();
});
