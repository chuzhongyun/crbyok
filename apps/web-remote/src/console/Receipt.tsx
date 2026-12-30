import { useEffect, useState } from "react";
import { api, Failure } from "./api";
import { label, t } from "./text";

// Keep only the opaque request ID in this tab. The status endpoint checks
// the current staff identity and role. Never persist or replay a mutation.
const key = "crbyok-console-action";
export function rememberAction(id?: string) {
  try {
    if (id) sessionStorage.setItem(key, id);
    else sessionStorage.removeItem(key);
  } catch {
    /* The live page still reports the response. */
  }
}
export function Receipt({ onSettled }: { onSettled: () => void }) {
  const [id, hide] = useState(() => {
    try {
      const value = sessionStorage.getItem(key);
      return value && /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(value)
        ? value
        : null;
    } catch {
      return null;
    }
  });
  const [status, set] = useState("");
  const [version, refresh] = useState(0);
  useEffect(() => {
    if (!id) return;
    const ac = new AbortController();
    void api<{ status: string }>(
      "actions/" + id,
      undefined,
      undefined,
      ac.signal,
    )
      .then(({ status }) => {
        if (ac.signal.aborted) return;
        set(status);
        if (!["queued", "pending"].includes(status)) {
          rememberAction();
          onSettled();
        }
      })
      .catch((err) => {
        if (ac.signal.aborted) return;
        if (err instanceof Failure && [401, 403, 404].includes(err.status)) {
          rememberAction();
          hide(null);
        } else set("unavailable");
      });
    return () => ac.abort();
  }, [id, version, onSettled]);
  if (!id) return null;
  return (
    <section className="receipt">
      <strong>{t("上次提交", "Previous submission")}</strong>
      <p role="status">
        {!status
          ? t("正在查询…", "Checking…")
          : status === "unavailable"
            ? t("尚未确认，请查询结果。", "Result unknown. Check again.")
            : label(status)}
      </p>
      <code>{id}</code>
      {["pending", "queued", "unavailable"].includes(status) && (
        <button onClick={() => refresh((n) => n + 1)}>
          {t("查询结果", "Check result")}
        </button>
      )}
      <button
        onClick={() => {
          rememberAction();
          hide(null);
        }}
      >
        {t("关闭", "Dismiss")}
      </button>
    </section>
  );
}
