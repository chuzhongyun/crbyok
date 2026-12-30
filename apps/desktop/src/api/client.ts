import {
  CONTROL_API_V2_PREFIX,
  createControlApi,
  type ArchiveImportResult,
  type ControlErrorEnvelope,
  type ControlRequestOptions,
  type ControlTransport,
} from "./generated";
import { assertSession, connectionEpoch, connectionState, controlSession, refreshControlSession } from "./session";

const packagedDesktop = typeof window !== "undefined"
  && ("__TAURI_INTERNALS__" in window
    || window.location.protocol === "tauri:"
    || window.location.hostname === "tauri.localhost");

const API_ROOT = "/__byok-api__/api";

/** A non-2xx answer in the stable v2 error envelope. */
export class ControlRequestError extends Error {
  readonly code: string;
  readonly status: number;
  readonly requestId: string | null;
  readonly details: unknown;

  constructor(message: string, status: number, code: string, requestId: string | null, details: unknown) {
    super(message);
    this.name = "ControlRequestError";
    this.status = status;
    this.code = code;
    this.requestId = requestId;
    this.details = details;
  }
}

const TOKEN_HEADER = "x-byok-token";
const IF_MATCH_HEADER = "if-match";

async function decodeError(response: Response): Promise<ControlRequestError> {
  let envelope: ControlErrorEnvelope | null = null;
  try {
    envelope = (await response.json()) as ControlErrorEnvelope;
  } catch {
    envelope = null;
  }
  const error = envelope?.error;
  const details = error?.details;
  const starting = response.status === 503 && details && typeof details === "object"
    && "reason" in details && details.reason === "startup";
  return new ControlRequestError(
    starting ? t("本地服务暂不可用，请稍后重试") : error?.message ?? `control request failed with HTTP ${response.status}`,
    response.status,
    error?.code ?? (response.status === 401 ? "unauthorized" : "internal"),
    error?.request_id ?? response.headers.get("x-request-id"),
    error?.details ?? null,
  );
}

async function send(
  method: string,
  path: string,
  options: (ControlRequestOptions & { body?: unknown }) | undefined,
  token: string,
  baseUrl: string,
): Promise<Response> {
  const headers = new Headers(options?.headers);
  // Fetch may synthesize no-cache for cache: "no-store". The Cursor
  // endpoint reserves no-cache for an explicit online compatibility check.
  if (path === "/harness/cursor/status" && !headers.has("cache-control")) {
    headers.set("cache-control", "no-store");
  }
  headers.set(TOKEN_HEADER, token);
  headers.set("accept", "application/json");
  if (options?.revision) headers.set(IF_MATCH_HEADER, options.revision);
  let body: string | undefined;
  if (options?.body !== undefined) {
    headers.set("content-type", "application/json");
    body = JSON.stringify(options.body);
  }
  return fetch(`${baseUrl}${CONTROL_API_V2_PREFIX}${path}`, {
    method,
    headers,
    body,
    signal: options?.signal,
    cache: "no-store",
    credentials: "omit",
    redirect: "error",
  });
}

// A wake probe blocks new writes. A response already in flight belongs to
// its original session and instance, including while decoding a large body.
function requestGuard(probe = false) {
  const generation = connectionEpoch();
  const instance = connectionState().instanceId;
  const check = (write = false) => {
    assertSession(generation, probe, write);
    if (!probe && instance !== connectionState().instanceId) {
      throw new Error(t("本地服务已更换，请重新检查配置"));
    }
  };
  return { generation, check };
}

function interrupted(cause: unknown) {
  return new Error(t("请稍后重试。若保存时连接中断，请先刷新并核对结果。"), { cause });
}

const transport: ControlTransport = {
  async request<T>(
    method: "GET" | "POST" | "PUT" | "DELETE",
    path: string,
    options?: ControlRequestOptions & { body?: unknown },
  ): Promise<T> {
    const { generation, check } = requestGuard(method === "GET" && path === "/meta");
    const write = method !== "GET";
    check(write);
    const session = controlSession();
    const attempt = async (token: string) => {
      try {
        return await send(method, path, options, token, session.baseUrl);
      } catch (cause) {
        if (write) throw interrupted(cause);
        throw cause;
      }
    };
    let response = await attempt(session.token);
    if (response.status === 401) {
      check(write);
      const token = await refreshControlSession(generation, session.token).catch(() => null);
      check(write);
      if (token) response = await attempt(token);
    }
    check();
    if (!response.ok) {
      const error = await decodeError(response);
      check();
      throw error;
    }
    if (response.status === 204) return undefined as T;
    const text = await response.text();
    check();
    return (text ? JSON.parse(text) : undefined) as T;
  },
};

/** Typed client generated from `crates/control-api`. */
export const controlApi = createControlApi(transport);

/** Returns whether `value` addresses the local control API. */
export function isControlApiUrl(value: string | URL): boolean {
  const raw = typeof value === "string" ? value : value.href;
  if (raw.startsWith("/")) {
    const path = raw.split(/[?#]/, 1)[0];
    if (path !== API_ROOT && !path.startsWith(`${API_ROOT}/`)) return false;
    return !raw.startsWith("//");
  }
  try {
    const url = new URL(raw);
    return (url.protocol === "http:" || url.protocol === "https:")
      && !url.username && !url.password
      && (url.pathname === API_ROOT || url.pathname.startsWith(`${API_ROOT}/`));
  } catch {
    return false;
  }
}

/** Authenticated fetch for binary resources (protected ad images, downloads, archive uploads). */
export async function fetchControlResource(value: string | URL, init?: RequestInit): Promise<Response> {
  if (!isControlApiUrl(value)) throw new Error(t("只能访问当前管理服务的资源"));
  const { generation, check } = requestGuard();
  const write = (init?.method ?? "GET").toUpperCase() !== "GET";
  check(write);
  const session = controlSession();
  const url = new URL(value.toString(), session.baseUrl);
  if (url.origin !== new URL(session.baseUrl).origin) throw new Error(t("只能访问当前管理服务的资源"));
  const attempt = (token: string) => {
    const headers = new Headers(init?.headers);
    if (token) headers.set(TOKEN_HEADER, token);
    else headers.delete(TOKEN_HEADER);
    check(write);
    return fetch(url, {
      ...init,
      headers,
      cache: "no-store",
      credentials: "omit",
      redirect: "error",
    });
  };
  let response: Response;
  try {
    response = await attempt(session.token);
    if (response.status === 401) {
      check(write);
      const token = await refreshControlSession(generation, session.token).catch(() => null);
      if (token) response = await attempt(token);
    }
  } catch (cause) {
    if (write) throw interrupted(cause);
    if (init?.signal?.aborted) throw cause;
    throw new Error(t("无法连接本地管理服务"), { cause });
  }
  check();
  if (!response.ok) {
    const error = await decodeError(response);
    check();
    throw error;
  }
  return response;
}

/** Downloads a binary attachment from a v2 control path. */
export async function downloadControlV2Resource(
  path: string,
  fallbackName: string,
  method: "GET" | "POST" = "GET",
): Promise<void> {
  const { check } = requestGuard();
  const response = await fetchControlResource(`${CONTROL_API_V2_PREFIX}${path}`, { method });
  const disposition = response.headers.get("content-disposition") ?? "";
  const filename = /filename="([^"]+)"/.exec(disposition)?.[1] ?? fallbackName;
  const blob = await response.blob();
  check();
  const objectUrl = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = objectUrl;
  anchor.download = filename;
  anchor.hidden = true;
  document.body.append(anchor);
  try { anchor.click(); }
  finally {
    anchor.remove();
    window.setTimeout(() => URL.revokeObjectURL(objectUrl), 1_000);
  }
}

/** Uploads a 2.x portable zip archive to `POST /storage/import/archive`. */
export async function uploadPortableArchive(file: Blob, overwrite = false): Promise<ArchiveImportResult> {
  const query = overwrite ? "?overwrite=true" : "";
  const { check } = requestGuard();
  const response = await fetchControlResource(
    `${CONTROL_API_V2_PREFIX}/storage/import/archive${query}`,
    {
      method: "POST",
      headers: { "content-type": "application/zip" },
      body: file,
    },
  );
  const result = await response.json();
  check();
  return result as ArchiveImportResult;
}

/** Opens an external HTTP/HTTPS URL via the desktop shell handler. */
export async function openExternalUrl(url: string): Promise<void> {
  await transport.request<void>("POST", "/desktop/open-external-url", { body: { url } });
}

/** Opens the managed CR BYOK application data directory in the OS file manager. */
export async function openDataDir(): Promise<void> {
  await transport.request<void>("POST", "/desktop/open-data-dir");
}

/** Writes text to the clipboard using Tauri in desktop mode or Web Clipboard API in browser mode. */
export async function copyTextToClipboard(text: string): Promise<void> {
  if (packagedDesktop) {
    const { writeText } = await import("@tauri-apps/plugin-clipboard-manager");
    await writeText(text);
  } else {
    if (!navigator.clipboard?.writeText) throw new Error(t("当前浏览器无法写入剪贴板，请手动复制。"));
    await navigator.clipboard.writeText(text);
  }
}

export function openLogsDir(): Promise<void> {
  return transport.request<void>("POST", "/desktop/open-logs-dir");
}
