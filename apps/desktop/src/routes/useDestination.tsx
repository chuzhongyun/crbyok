import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { useBlocker, useLocation, useNavigate, useSearchParams } from "react-router-dom";
import { useConnection } from "../shell/ConnectionProvider";
import { ConfirmDialog } from "../ui/ConfirmDialog";
import { Modal } from "../ui/Modal";
import { Button } from "../ui/Button";
import { objectKey } from "./destinations";

type LeaveRule = "page" | "object" | "busy";
const Guards = createContext<Set<LeaveRuleBox> | null>(null);
type LeaveRuleBox = { rule: LeaveRule; discard?: () => void };

export function useDraftGuard(dirty: boolean, rule: LeaveRule = "object", discard?: () => void) {
  const guards = useContext(Guards);
  const box = useRef<LeaveRuleBox>({ rule }).current;
  useLayoutEffect(() => {
    if (!guards || !dirty) return;
    box.rule = rule;
    box.discard = discard;
    guards.add(box);
    return () => {
      guards.delete(box);
    };
  }, [guards, dirty, rule, box, discard]);
  return () => guards?.delete(box);
}

export function DraftLeaveDialog({
  cancel,
  keep,
  discard,
}: {
  cancel: () => void;
  keep: () => void;
  discard: () => void;
}) {
  return (
    <Modal
      open
      title={t("有未保存修改")}
      role="alertdialog"
      onClose={cancel}
      closeLabel={t("继续编辑")}
      secondaryAction={
        <Button variant="danger" onClick={discard}>
          {t("放弃修改")}
        </Button>
      }
      submitLabel={t("保留草稿并离开")}
      onSubmit={keep}
    >
      {t("草稿只保留普通配置。密钥、请求头和备注需要重新填写。")}
    </Modal>
  );
}

// Keep list filters in memory only, scoped to one backend and history entry.
const Views = createContext<Map<string, Map<string, unknown>> | null>(null);
export function useReturnState<T>(field: string, initial: T | (() => T)) {
  const views = useContext(Views);
  const { key } = useLocation();
  const result = useState<T>(() => {
    const entry = views?.get(key);
    if (entry?.has(field)) return entry.get(field) as T;
    return typeof initial === "function" ? (initial as () => T)() : initial;
  });
  const [value] = result;
  useLayoutEffect(() => {
    if (!views) return;
    const entry = views.get(key) ?? new Map<string, unknown>();
    entry.set(field, value);
    views.set(key, entry);
    if (views.size > 40) views.delete(views.keys().next().value!);
  }, [views, key, field, value]);
  return result;
}

export function NavigationBoundary({ children }: { children: ReactNode }) {
  const guards = useRef(new Set<LeaveRuleBox>()).current;
  const { instanceId } = useConnection();
  const views = useMemo(() => new Map<string, Map<string, unknown>>(), [instanceId]);
  const blocker = useBlocker(({ currentLocation: from, nextLocation: to }) => {
    const changed = objectKey(from.pathname, from.search) !== objectKey(to.pathname, to.search);
    return Array.from(guards).some(({ rule }) => rule !== "object" || changed);
  });
  const busy = Array.from(guards).some((g) => g.rule === "busy");
  useEffect(() => {
    const warn = (event: BeforeUnloadEvent) => {
      if (guards.size) event.preventDefault();
    };
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, [guards]);
  return (
    <Guards.Provider value={guards}>
      <Views.Provider value={views}>{children}</Views.Provider>
      {blocker.state === "blocked" && !busy && Array.from(guards).some((g) => g.discard) ? (
        <DraftLeaveDialog
          cancel={blocker.reset}
          keep={blocker.proceed}
          discard={() => {
            for (const guard of guards) guard.discard?.();
            blocker.proceed();
          }}
        />
      ) : (
        blocker.state === "blocked" && (
          <ConfirmDialog
            open
            title={busy ? t("保存中…") : t("放弃未保存的修改？")}
            confirmLabel={busy ? t("关闭") : t("放弃修改")}
            onCancel={blocker.reset}
            onConfirm={busy ? blocker.reset : blocker.proceed}
          >
            {busy ? t("请等待保存完成") : t("切换后将丢失当前表单中的修改。")}
          </ConfirmDialog>
        )
      )}
    </Guards.Provider>
  );
}

export function useDestination() {
  const loc = useLocation();
  const navigate = useNavigate();
  return useCallback(
    (to: string) => navigate(to, { state: { from: loc.pathname + loc.search } }),
    [navigate, loc.pathname, loc.search],
  );
}
export function usePageTab(key = "tab") {
  const { state } = useLocation();
  const [params, setParams] = useSearchParams();
  return [
    params.get(key) ?? "",
    (value: string) => {
      const next = new URLSearchParams(params);
      next.set(key, value);
      next.delete("focus");
      setParams(next, { state, replace: !!state?.from });
    },
  ] as const;
}

// The page may be lazy, in a collapsed section or still waiting for a query.
export function useTargetFocus() {
  const loc = useLocation();
  useEffect(() => {
    const focus = new URLSearchParams(loc.search).get("focus");
    if (!focus || !/^[a-z0-9-]+$/.test(focus)) return;
    const root = document.querySelector("main");
    if (!root) return;
    const observer = new MutationObserver(seek);
    let frame = 0;
    function seek() {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        const item = root?.querySelector<HTMLElement>('[data-focus="' + focus + '"]');
        if (!item || item.closest("[hidden]")) return;
        for (let el: HTMLElement | null = item; el; el = el.parentElement)
          if (el instanceof HTMLDetailsElement) el.open = true;
        if (!item.getClientRects().length) return;
        observer.disconnect();
        const control = item.querySelector<HTMLElement>("button:not(:disabled),input:not(:disabled),summary,a");
        if (!control) item.tabIndex = -1;
        (control ?? item).focus({ preventScroll: true });
        item.scrollIntoView({ block: "center", behavior: "instant" });
        item.animate?.(
          [
            { backgroundColor: "var(--vscode-list-activeSelectionBackground)" },
            { backgroundColor: "transparent" },
          ],
          1800,
        );
      });
    }
    observer.observe(root, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ["hidden", "open", "data-focus"],
    });
    seek();
    const timeout = window.setTimeout(() => observer.disconnect(), 10000);
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
      clearTimeout(timeout);
    };
  }, [loc.key, loc.search]);
}
