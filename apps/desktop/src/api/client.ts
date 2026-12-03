import {
  CONTROL_API_V2_PREFIX,
  createControlApi,
  type ArchiveImportResult,
  type ControlErrorEnvelope,
  type ControlRequestOptions,
  type ControlTransport,
} from "./generated";
import { controlSession, refreshControlSession } from "./session";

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
  return new ControlRequestError(
    error?.message ?? `control request failed with HTTP ${response.status}`,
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

const transport: ControlTransport = {
  async request<T>(
    method: "GET" | "POST" | "PUT" | "DELETE",
    path: string,
    options?: ControlRequestOptions & { body?: unknown },
  ): Promise<T> {
    const session = await controlSession();
    let response = await send(method, path, options, session.token, session.baseUrl);
    if (response.status === 401) {
      // Session tokens expire; the desktop shell can mint a replacement
      // without restarting the backend. A browser dev tab has no shell.
      try {
        const token = await refreshControlSession();
        response = await send(method, path, options, token, session.baseUrl);
      } catch {
        // Fall through and report the original 401.
      }
    }
    if (!response.ok) throw await decodeError(response);
    if (response.status === 204) return undefined as T;
    const text = await response.text();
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
  const session = await controlSession();
  const attempt = (token: string) => {
    const headers = new Headers(init?.headers);
    if (token) headers.set(TOKEN_HEADER, token);
    else headers.delete(TOKEN_HEADER);
    return fetch(new URL(value.toString(), session.baseUrl), {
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
      try {
        response = await attempt(await refreshControlSession());
      } catch {
        // Keep the original 401.
      }
    }
  } catch (cause) {
    if (init?.signal?.aborted) throw cause;
    throw new Error(t("无法连接本地管理服务"), { cause });
  }
  if (!response.ok) throw await decodeError(response);
  return response;
}

/** Downloads a binary attachment from a v2 control path. */
export async function downloadControlV2Resource(
  path: string,
  fallbackName: string,
  method: "GET" | "POST" = "GET",
): Promise<void> {
  const response = await fetchControlResource(`${CONTROL_API_V2_PREFIX}${path}`, { method });
  const disposition = response.headers.get("content-disposition") ?? "";
  const filename = /filename="([^"]+)"/.exec(disposition)?.[1] ?? fallbackName;
  const objectUrl = URL.createObjectURL(await response.blob());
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
  const response = await fetchControlResource(
    `${CONTROL_API_V2_PREFIX}/storage/import/archive${query}`,
    {
      method: "POST",
      headers: { "content-type": "application/zip" },
      body: file,
    },
  );
  return (await response.json()) as ArchiveImportResult;
}

/** Opens an external HTTP/HTTPS URL via the desktop shell handler. */
export async function openExternalUrl(url: string): Promise<void> {
  await transport.request<void>("POST", "/desktop/open-external-url", { body: { url } });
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
