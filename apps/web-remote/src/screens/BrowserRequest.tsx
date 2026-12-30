import { useEffect, useState, useRef } from "react";
import { browserName } from "./browserName";
import { identityAction } from "../connection/identityAction";
import {
  apply,
  UncertainEnrollment,
  type Check,
} from "../connection/enrollment";
import type { Computer, Me } from "../connection/account";
import { tr } from "../i18n";

export function BrowserRequest({
  me,
  pc,
  changed,
}: {
  me: Me;
  pc: Computer;
  changed: () => Promise<void>;
}) {
  const [label, setLabel] = useState(browserName);
  const [check, setCheck] = useState<Check>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [now, clock] = useState(Date.now);
  const active = useRef<AbortController | null>(null);
  useEffect(() => () => active.current?.abort(), []);
  useEffect(() => {
    if (!check) return;
    const timer = setInterval(() => clock(Date.now()), 500);
    return () => clearInterval(timer);
  }, [check]);
  async function start() {
    if (active.current) return;
    const controller = new AbortController();
    active.current = controller;
    setBusy(true);
    setError("");
    clock(Date.now());
    try {
      await apply(me, pc, label.trim(), controller.signal, setCheck);
      await changed();
    } catch (e) {
      if (e instanceof UncertainEnrollment) await changed();
      if (!controller.signal.aborted) {
        setError(
          e instanceof Error && e.message === "rejected"
            ? tr("电脑已拒绝申请")
            : tr("申请未完成，请刷新核对授权或重新验证。"),
        );
      }
    } finally {
      active.current = null;
      setBusy(false);
      setCheck(undefined);
    }
  }
  if (!me.recent)
    return (
      <>
        <button
          onClick={() =>
            void identityAction(me, "reauthenticate").catch(() =>
              setError(tr("平台暂不可用")),
            )
          }
        >
          {tr("重新验证")}
        </button>
        {error && <p role="alert">{error}</p>}
      </>
    );
  return (
    <div>
      {check ? (
        <p role="status">
          {tr("在电脑端的 Web 浏览器设置输入核对码")}{" "}
          <strong data-testid="approval-code">{check.code}</strong> ·{" "}
          {Math.max(0, Math.ceil((check.expires - now) / 1000))} s
        </p>
      ) : (
        <>
          {!me.browser_id && (
            <label>
              {tr("浏览器名称")}{" "}
              <input
                maxLength={64}
                disabled={busy}
                value={label}
                onBlur={() => { if (!label.trim()) setLabel(browserName()); }}
                onChange={(e) => setLabel(e.target.value)}
              />
            </label>
          )}
          <button disabled={busy || !label.trim()} onClick={() => void start()}>
            {tr("申请访问此电脑")}
          </button>
        </>
      )}
      {busy && (
        <button onClick={() => active.current?.abort()}>
          {tr("取消申请")}
        </button>
      )}
      {error && <p role="alert">{error}</p>}
    </div>
  );
}
