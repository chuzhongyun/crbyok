export type Staff = {
  id: string;
  role: "owner" | "admin" | "support" | "auditor";
  recent: boolean;
  csrf: string;
};
export type Member = {
  id: string;
  email: string;
  verified: boolean;
  registered: string;
  banned: boolean;
  reason: string | null;
  version: number;
};
export type Settings = {
  fresh: boolean;
  revision: number;
  title: string;
  announcement: string;
  maintenance: boolean;
  stopped: boolean;
  accepting: boolean;
  max_hours: number;
};
export type Action = {
  subjects?: string[];
  revisions?: number[];
  action: string;
  target?: string;
  amount?: number;
  message?: string;
  expected: number;
  reason: string;
};
export class Failure extends Error {
  constructor(public status: number) {
    super(String(status));
  }
}
export async function api<T>(
  path: string,
  staff?: Staff,
  body?: unknown,
  signal?: AbortSignal,
): Promise<T> {
  const writing = body !== undefined;
  const response = await fetch(
    path === "logout" ? "/console/auth/logout" : "/console/api/v1/" + path,
    {
      method: writing ? "POST" : "GET",
      credentials: "same-origin",
      redirect: "error",
      cache: "no-store",
      headers: writing
        ? {
            "Content-Type": "application/json",
            "X-CSRF-Token": staff?.csrf ?? "",
          }
        : {},
      signal: signal
        ? AbortSignal.any([signal, AbortSignal.timeout(12000)])
        : AbortSignal.timeout(12000),
      body: JSON.stringify(body),
    },
  );
  if (response.status === 401 && path !== "me")
    window.dispatchEvent(new Event("staff-expired"));
  if (!response.ok) throw new Failure(response.status);
  return response.status === 204 ||
    (response.status === 202 && path !== "actions")
    ? (undefined as T)
    : response.json();
}
export async function execute(me: Staff, input: Action, id: string) {
  const check = async () => api<{ status: string }>("actions/" + id);
  try {
    await api("actions", me, { ...input, id, confirm: true });
  } catch (e) {
    if (e instanceof Failure && e.status < 500) throw e;
    await check();
  }
  for (let i = 0; i < 10; i++) {
    await new Promise((resolve) => setTimeout(resolve, 500));
    const { status } = await check();
    if (status !== "queued") return status;
  }
  return "queued";
}
