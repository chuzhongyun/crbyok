import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../../src/api/session", () => ({
  connectionEpoch: () => 1,
  connectionState: () => ({ instanceId: "one" }),
  assertSession: vi.fn(),
  controlSession: vi.fn(),
  refreshControlSession: vi.fn(),
}));

import { ControlRequestError, controlApi, uploadPortableArchive } from "../../src/api/client";
import type { ModelInput } from "../../src/api/generated";
import { controlSession, refreshControlSession } from "../../src/api/session";

const session = vi.mocked(controlSession);
const refresh = vi.mocked(refreshControlSession);
const fetchMock = vi.fn<typeof fetch>();
const modelInput = {} as ModelInput;

function jsonResponse(body: unknown, init: ResponseInit = {}) {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "content-type": "application/json" },
    ...init,
  });
}

function headersOf(call: [RequestInfo | URL, RequestInit?]) {
  return Object.fromEntries(new Headers(call[1]?.headers));
}

beforeEach(() => {
  vi.stubGlobal("fetch", fetchMock);
  session.mockReturnValue({ baseUrl: "http://127.0.0.1:55964", token: "session-token" });
  refresh.mockResolvedValue("refreshed-token");
});

afterEach(() => {
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

describe("control transport", () => {
  it("only requests an online compatibility check on explicit refresh", async () => {
    fetchMock.mockImplementation(async () => jsonResponse({}));
    await controlApi.harnessCursorStatus();
    await controlApi.harnessCursorStatus({ headers: { "Cache-Control": "no-cache" } });
    expect(fetchMock.mock.calls.map(call => headersOf(call)["cache-control"])).toEqual(["no-store", "no-cache"]);
  });

  it("sends the session token in a header, never in the URL", async () => {
    fetchMock.mockResolvedValue(jsonResponse({ revision: "rev-1", items: [] }));

    await expect(controlApi.modelsList()).resolves.toEqual({ revision: "rev-1", items: [] });

    const call = fetchMock.mock.calls[0];
    expect(call[0]).toBe("http://127.0.0.1:55964/__byok-api__/api/v2/models");
    expect(String(call[0])).not.toContain("session-token");
    const headers = headersOf(call);
    expect(Object.values(headers)).toContain("session-token");
    expect(call[1]?.method).toBe("GET");
  });

  it("turns the revision into an If-Match header", async () => {
    fetchMock.mockResolvedValue(jsonResponse({ id: "model-1" }));

    await controlApi.modelsUpdate("model-1", "rev-42", modelInput);

    const call = fetchMock.mock.calls[0];
    expect(call[0]).toBe("http://127.0.0.1:55964/__byok-api__/api/v2/models/model-1");
    expect(call[1]?.method).toBe("PUT");
    expect(headersOf(call)["if-match"]).toBe("rev-42");
    expect(JSON.parse(String(call[1]?.body))).toEqual(modelInput);
  });

  it("refreshes an expired session once and replays the request", async () => {
    fetchMock
      .mockResolvedValueOnce(
        jsonResponse(
          { error: { code: "unauthorized", message: "expired", request_id: "req-1" } },
          { status: 401, headers: { "x-request-id": "req-1" } },
        ),
      )
      .mockResolvedValueOnce(jsonResponse({ revision: "rev-2", items: [] }));

    await expect(controlApi.modelsList()).resolves.toEqual({ revision: "rev-2", items: [] });

    expect(session).toHaveBeenCalledTimes(1);
    expect(refresh).toHaveBeenCalledTimes(1);
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(Object.values(headersOf(fetchMock.mock.calls[0]))).toContain("session-token");
    expect(Object.values(headersOf(fetchMock.mock.calls[1]))).toContain("refreshed-token");
  });

  it("reports the stable error envelope when a retried request also fails", async () => {
    fetchMock.mockResolvedValue(
      jsonResponse(
        { error: { code: "unauthorized", message: "expired", request_id: "req-2" } },
        { status: 401 },
      ),
    );

    const failure = controlApi.modelsList();
    await expect(failure).rejects.toBeInstanceOf(ControlRequestError);
    await expect(failure).rejects.toMatchObject({
      code: "unauthorized",
      status: 401,
      requestId: "req-2",
    });
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it("preserves a network failure after refreshing an expired session", async () => {
    const offline = new TypeError("Failed to fetch");
    fetchMock.mockResolvedValueOnce(jsonResponse({}, { status: 401 })).mockRejectedValueOnce(offline);
    await expect(controlApi.meta()).rejects.toBe(offline);
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it("keeps conflict details and the request id for the caller", async () => {
    fetchMock.mockResolvedValue(
      jsonResponse(
        {
          error: {
            code: "revision_conflict",
            message: "the model list changed since it was read",
            request_id: "req-3",
            details: { current: "rev-b" },
          },
        },
        { status: 409 },
      ),
    );

    await expect(controlApi.modelsUpdate("model-1", "rev-a", modelInput)).rejects.toMatchObject({
      code: "revision_conflict",
      status: 409,
      requestId: "req-3",
      details: { current: "rev-b" },
    });
  });

  it("falls back to the response headers when the body is not an envelope", async () => {
    fetchMock.mockResolvedValue(
      new Response("upstream exploded", {
        status: 502,
        headers: { "x-request-id": "req-4" },
      }),
    );

    await expect(controlApi.callsList({})).rejects.toMatchObject({
      code: "internal",
      status: 502,
      requestId: "req-4",
    });
  });

  it("resolves an empty body with undefined", async () => {
    fetchMock.mockResolvedValue(new Response(null, { status: 204 }));

    await expect(controlApi.modelsDelete("model-1", "rev-1")).resolves.toBeUndefined();
    expect(headersOf(fetchMock.mock.calls[0])["if-match"]).toBe("rev-1");
  });
});

it("does not replay a timed out write or a 503", async () => {
  fetchMock.mockRejectedValueOnce(new DOMException("timeout", "TimeoutError"));
  await expect(controlApi.modelsUpdate("m", "r", modelInput)).rejects.toThrow("核对结果");
  expect(fetchMock).toHaveBeenCalledTimes(1);
  fetchMock.mockResolvedValueOnce(new Response(null, { status: 503 }));
  await expect(controlApi.modelsDelete("m", "r")).rejects.toMatchObject({ status: 503 });
  expect(fetchMock).toHaveBeenCalledTimes(2);
});

it("retries an archive upload only once on explicit 401 at the same origin", async () => {
  fetchMock.mockResolvedValue(new Response(null, { status: 401 }));
  await expect(uploadPortableArchive(new Blob(["fixture"]))).rejects.toMatchObject({ status: 401 });
  expect(fetchMock).toHaveBeenCalledTimes(2);
  const [first, second] = fetchMock.mock.calls;
  expect(String(second[0])).toBe(String(first[0]));
  expect(headersOf(second)["x-byok-token"]).toBe("refreshed-token");
});
