import { resolveModel } from "@crbyok/remote-ui";
import { useEffect, useRef, useState } from "react";
import {
  mobileBridge,
  type ActiveConnectionStatus,
  type LinkFileChange,
  type LinkModelParams,
  type LinkSessionSummary,
  type LinkSkill,
  type SessionView,
} from "../bridge";
import type { ChatLibrary } from "../state/library";
import { TaskPanel } from "../components/TaskPanel";
import { useActiveSession } from "../hooks/useActiveSession";
import { draftImages, draftKey } from "../state/drafts";
import type { EffectiveLang, Strings } from "../i18n/strings";
import type { MobilePreferences } from "../state/preferences";
import { canKeep, canUndo } from "@crbyok/remote-ui";
import { ChatScreen } from "./ChatScreen";

interface Props {
  library: ChatLibrary;
  status: ActiveConnectionStatus;
  device: string;
  sessionId: string;
  session: LinkSessionSummary | null;
  workspace?: string | null;
  creating: boolean;
  interaction?: string;
  cached: SessionView | null;
  prefs: MobilePreferences;
  updatePrefs: (patch: Partial<MobilePreferences>) => void;
  skills: LinkSkill[];
  lang: EffectiveLang;
  strings: Strings;
  reconnecting: boolean;
  onBack: () => void;
  onCreated: (sid: string) => void;
  onReconnect: () => void;
  onFiles: (workspace: string) => void;
  onError: (message: string) => void;
}

type Receipt = { session_id: string; turn_id: string };

export function ActiveChat({
  library,
  status,
  device,
  sessionId,
  session,
  workspace,
  creating,
  interaction,
  cached,
  prefs,
  updatePrefs,
  skills,
  strings,
  lang,
  reconnecting,
  onBack,
  onCreated,
  onReconnect,
  onFiles,
  onError,
}: Props) {
  const client = session?.client ?? "cursor";
  const target = status.state?.clients.find((c) => c.id === client);
  const epoch = target?.epoch ?? 0;
  const connection = status.connection_id;
  const connected = status.connected && device === status.device_id;
  const enabled = Boolean(connected && target?.enabled && target.ready && target.connected);
  const sub = useActiveSession(
    connection,
    epoch,
    creating ? null : sessionId,
    enabled && !!session,
    cached,
    onError,
  );
  const [model, setModel] = useState("");
  const [draftParams, setParams] = useState<LinkModelParams>({});
  const models = status.state?.models ?? [];
  const { activeModel, selected, options } = resolveModel(models, client, session, model, draftParams);
  const [busy, setBusy] = useState(false);
  const writing = useRef(false);
  const isMounted = useRef(false);
  useEffect(() => {
    isMounted.current = true;
    return () => {
      isMounted.current = false;
    };
  }, []);
  const key = draftKey(device, client, sessionId);
  const receiptKey = key + ".receipt";
  const [checking, setChecking] = useState(false);
  const [unknown, setUnknown] = useState(() => localStorage.getItem(receiptKey));
  const writable = enabled && sub.foreground && (creating || (sub.ready && session?.hydrated === true));
  const view = sub.view;
  const visited = !!session && !creating;
  useEffect(() => {
    if (visited) library.update(sessionId, "recent");
  }, [visited, sessionId, library.update]);
  const call = <T,>(method: string, data: Record<string, unknown> = {}) =>
    mobileBridge.sessionAction<T>(connection, method, {
      ...data,
      epoch,
      serial: sub.serial,
      session: creating ? null : sessionId,
    });
  const act = async (job: () => Promise<void>) => {
    if (writing.current || !writable || document.hidden || (!creating && !sub.current())) return false;
    writing.current = true;
    setBusy(true);
    try {
      await job();
      return true;
    } catch (error) {
      if (isMounted.current) {
        onError(
          String(error).includes("unknown:")
            ? strings.connectionLost
            : String(error).includes("no longer pending")
              ? strings.expired
              : String(error),
        );
        if (!creating) sub.refresh();
      }
      return false;
    } finally {
      writing.current = false;
      if (isMounted.current) setBusy(false);
    }
  };
  const complete = (receipt: Receipt, operation: string) => {
    if (!isMounted.current || localStorage.getItem(receiptKey) !== operation) return;
    localStorage.removeItem(receiptKey);
    localStorage.removeItem(key);
    localStorage.removeItem(key + ".paths");
    draftImages.delete(key);
    setUnknown(null);
    setModel("");
    setParams({});
    if (creating) onCreated(receipt.session_id);
  };
  const [reviewResult, setReviewResult] = useState<{ applied: string[]; conflicts: string[] } | null>(
    null,
  );
  const review = async (method: "keep" | "undo", files: LinkFileChange[], automaticTurn?: string) => {
    if (view?.state !== "idle" || !(method === "keep" ? canKeep(files) : canUndo(files)))
      return;
    await act(async () => {
      const targets = files.map(({ path, revision }) => ({ path, revision }));
      const result = await call<{ applied: string[]; conflicts: string[] }>(method, {
        targets,
        automatic_turn: automaticTurn,
      });
      if (!isMounted.current) return;
      setReviewResult(result);
      if (result.conflicts.length) sub.refresh();
    });
  };
  const [reset, setReset] = useState(0);
  const requested = interaction
    ? view?.pending_interactions.find((x) => x.interaction_id === interaction)
    : view?.pending_interactions[0];
  const [focusAgent, setFocusAgent] = useState(!!interaction || session?.state === "awaiting_input");
  const [located, setLocated] = useState(false);
  useEffect(() => {
    if ((!interaction && !requested) || !writable || located) return;
    if (!requested && view?.state === "awaiting_input" && !view.pending_interactions.length) return;
    if (!requested) onError(strings.expired);
    else
      document
        .getElementById("approval-" + requested.interaction_id)
        ?.scrollIntoView({ block: "center" });
    setLocated(true);
  }, [interaction, requested, writable, located, onError, strings, view]);
  return (
    <>
      {writable && !busy && view?.state === "idle" && view.file_changes?.some((f) => !f.restorable || !f.revision) && (
        <div className="conn-banner">
          <span>{canKeep(view.file_changes) ? strings.keepOnly : strings.unavailableBase}</span>
          <button className="conn-banner-btn" onClick={sub.refresh}>
            {strings.refreshChanges}
          </button>
        </div>
      )}
      {reviewResult && (
        <div
          role="status"
          className={"conn-banner review-result" + (reviewResult.conflicts.length ? "" : " success")}
        >
          <div>
            {reviewResult.applied.length > 0 && (
              <div>
                {strings.applied} {reviewResult.applied.length} · {reviewResult.applied.join(", ")}
              </div>
            )}
            {reviewResult.conflicts.length > 0 && (
              <div>
                {strings.conflicts} {reviewResult.conflicts.length} · {strings.conflict} ·{" "}
                {reviewResult.conflicts.join(", ")}
              </div>
            )}
          </div>
          <button className="conn-banner-btn" onClick={() => setReviewResult(null)}>
            {strings.done}
          </button>
        </div>
      )}
      {unknown && (
        <div className="conn-banner delivery-warning">
          <span>{strings.unknownResult}</span>
          <button
            className="conn-banner-btn"
            disabled={!writable || busy || checking}
            onClick={async () => {
              try {
                setChecking(true);
                const receipt = await call<Receipt>("receipt", { operation: unknown });
                if (!isMounted.current || localStorage.getItem(receiptKey) !== unknown) return;
                if (
                  !receipt.turn_id ||
                  !receipt.session_id ||
                  (!creating && receipt.session_id !== sessionId)
                ) {
                  onError(strings.unknownResult);
                  return;
                }
                complete(receipt, unknown);
                setReset((n) => n + 1);
                sub.refresh();
              } catch (e) {
                if (isMounted.current) onError(String(e));
              } finally {
                setChecking(false);
              }
            }}
          >
            {strings.checkReceipt}
          </button>
          <button
            className="conn-banner-btn"
            disabled={!writable || busy || checking}
            onClick={() => {
              localStorage.removeItem(receiptKey);
              setUnknown(null);
            }}
          >
            {strings.resend}
          </button>
        </div>
      )}
      <ChatScreen
        key={reset}
        draftKey={key}
        library={library}
        creating={creating}
        preferredRoot={workspace}
        organize={(change, value) =>
          act(async () => {
            if (!session) throw new Error(strings.noSession);
            await call("organize", { change, value, previous: session[change] ?? false });
          })
        }
        taskPanel={
          session &&
          view &&
          !creating && (
            <TaskPanel
              key={"task-" + sub.serial}
              session={session}
              view={view}
              connection={connection}
              epoch={epoch}
              enabled={!!writable}
              busy={busy}
              strings={strings}
              stop={(task) =>
                act(async () => {
                  await call("stopTask", { task: task.id, since: task.since_ms });
                })
              }
            />
          )
        }
        session={session}
        sessionId={sessionId}
        view={view}
        models={models}
        skills={skills}
        selectedModel={selected?.id ?? ""}
        onSelectModel={(id) => {
          setModel(id);
          setParams(id && id === activeModel?.id ? options : {});
        }}
        modelParams={options}
        onUpdateModelParams={(next) => {
          setModel(selected?.id ?? session?.model_id ?? "");
          setParams(next);
        }}
        surface={focusAgent ? "agent" : prefs.chatSurface}
        onChangeSurface={(chatSurface) => {
          setFocusAgent(false);
          updatePrefs({ chatSurface });
        }}
        autoKeepChanges={prefs.autoKeepChanges}
        onToggleAutoKeep={(autoKeepChanges) => updatePrefs({ autoKeepChanges })}
        reconnecting={reconnecting}
        offlineMode={!connected}
        readOnly={!writable}
        readOnlyReason={
          !target?.enabled
            ? strings.clientNotExposedHint
            : !target?.connected
              ? strings.cursorOffline
              : enabled && !session && !creating
                ? strings.noSession
                : strings.syncing
        }
        uncertain={!!unknown}
        onReconnectNow={connected ? sub.refresh : onReconnect}
        prefs={prefs}
        lang={lang}
        strings={strings}
        busy={busy}
        loading={!creating && connected && !writable && !sub.failed}
        onBack={onBack}
        onOpenWorkspaceFiles={onFiles}
        onError={onError}
        onSend={async (text, mode, modelId, images, references) => {
          if (unknown || localStorage.getItem(receiptKey)) return false;
          return act(async () => {
            const operation =
              crypto.randomUUID?.() ??
              "10000000-1000-4000-8000-100000000000".replace(/[018]/g, (c) =>
                (
                  Number(c) ^
                  (crypto.getRandomValues(new Uint8Array(1))[0] & (15 >> (Number(c) / 4)))
                ).toString(16),
              );
            localStorage.setItem(receiptKey, operation);
            try {
              const result = await call<Receipt>(images?.length ? "sendWithImages" : "send", {
                operation,
                client,
                workspace,
                text,
                mode,
                model: selected?.id || modelId,
                model_params: selected && Object.keys(options).length ? options : undefined,
                images,
                references,
              });
              complete(result, operation);
            } catch (e) {
              if (/unknown|timed out|closed early|decode Cursor|timeout|disconnect/i.test(String(e)))
                setUnknown(operation);
              else if (localStorage.getItem(receiptKey) === operation)
                localStorage.removeItem(receiptKey);
              throw e;
            }
          });
        }}
        onLoadEarlier={sub.earlier}
        onCancelQueued={async (turn_id) => {
          await act(() => call("cancelQueued", { turn_id }));
        }}
        onStop={async () => {
          if (view?.active_turn_id) await act(() => call("stop", { turn_id: view.active_turn_id }));
        }}
        onKeepChanges={(files, turn) => review("keep", files, turn)}
        onUndoChanges={(files) => review("undo", files)}
        onOpenInIde={async (workspace, path) => {
          await act(() => call("openInIde", { workspace, path }));
        }}
        onAnswerInteraction={async (interaction_id, verdict) => {
          const pending = view?.pending_interactions.find((x) => x.interaction_id === interaction_id);
          if (!pending?.turn_id || pending.kind === "desktop") return;
          await act(() => call("answer", { interaction_id, turn_id: pending.turn_id, verdict }));
        }}
      />
    </>
  );
}
