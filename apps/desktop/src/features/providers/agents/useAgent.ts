import { Channel, invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import type { SelectOption } from "../../../ui/Select";

type Status = "idle" | "connecting" | "download" | "login" | "ready" | "model" | "prompt" | "logout" | "error";
type CliStatus = "missing" | "signedOut" | "authorized";
type Account = CliStatus | "checking" | "expired" | "unknown";


// This flag only distinguishes a returning user from a first login. Only the
// official CLI can establish a current authorization. Never store credentials.
function authorization(profileId: string | undefined, state: CliStatus, explicitLogout = false): Account {
  const priorLogin = "crbyok.antigravity.previouslyAuthorized" + (profileId ? "." + profileId : "");
  try {
    if (explicitLogout) localStorage.removeItem(priorLogin);
    if (state === "authorized") localStorage.setItem(priorLogin, "1");
    if (state === "signedOut" && !explicitLogout && localStorage.getItem(priorLogin) === "1") return "expired";
  } catch { /* The live CLI result still works when storage is unavailable. */ }
  return state;
}
type Event =
  | { type: "download" | "auth" | "signedOut" }
  | { type: "denied" }
  | { type: "ready"; models: SelectOption[]; model: string; levels: SelectOption[]; effort: string | null }
  | { type: "chunk"; text: string }
  | { type: "done"; reason: string }
  | { type: "error"; code: string };
type Turn = { question: string; answer: string; denied?: boolean; reason?: string };
type Action = { type: "login" | "logout" | "disconnect" }
  | { type: "model"; model: string }
  | { type: "prompt"; text: string; model: string; effort?: string };

export type AgentKind = "codex" | "antigravity";

function send(kind: AgentKind, id: string, action: Action) {
  return invoke<void>("agent_action", { kind, id, action });
}

export function useAgent(kind: AgentKind = "antigravity", profileId?: string) {
  const active = useRef<string | null>(null);
  const probe = useRef(0);
  const [account, setAccount] = useState<Account>("checking");
  const [status, setStatus] = useState<Status>("idle");
  const [error, setError] = useState("");
  const [turns, setTurns] = useState<Turn[]>([]);
  const [levels, setLevels] = useState<SelectOption[]>([]);
  const [effort, setEffort] = useState("");
  const [model, setModel] = useState("");
  const [models, setModels] = useState<SelectOption[]>([]);

  function close() {
    const id = active.current;
    active.current = null;
    if (id) void send(kind, id, { type: "disconnect" }).catch(() => undefined);
  }
  const check = useCallback(() => {
    if (active.current) return;
    const token = ++probe.current;
    setAccount("checking");
    setStatus("idle");
    void invoke<CliStatus>("agent_status", { kind }).then((value) => {
      if (probe.current === token) setAccount(kind === "codex" ? value : authorization(profileId, value));
    }).catch((reason) => {
      if (probe.current !== token) return;
      setAccount("unknown");
      setError(reason === "timeout" || reason === "session" ? "check" : String(reason));
      setStatus("error");
    });
  }, [kind, profileId]);

  useEffect(() => {
    check();
    window.addEventListener("focus", check);
    window.addEventListener("pagehide", close);
    return () => {
      probe.current++;
      window.removeEventListener("focus", check);
      window.removeEventListener("pagehide", close);
      close();
    };
  }, [check]);

  function fail(id: string, code: unknown) {
    if (id !== active.current) return;
    close();
    if (code === "auth" && kind === "antigravity") {
      setAccount(authorization(profileId, "signedOut"));
      setTurns([]);
      setStatus("idle");
      return;
    }
    if (code === "logout" || code === "session" || code === "launch") setAccount("unknown");
    setError(String(code));
    setStatus("error");
  }

  function connect(intent: "login" | "chat" | "logout" = "chat") {
    probe.current++;
    close();
    let loginRequested = false;
    const id = crypto.randomUUID();
    active.current = id;
    setStatus("connecting");
    setTurns([]);
    setModels([]);
    setModel("");
    setEffort("");
    setLevels([]);
    const events = new Channel<Event>();
    events.onmessage = (event) => {
      if (active.current !== id) return;
      switch (event.type) {
        case "error":
          fail(id, event.code);
          break;
        case "auth":
          setTurns([]);
          setAccount(authorization(profileId, "signedOut"));
          if (intent === "login" && !loginRequested) {
            loginRequested = true;
            action({ type: "login" });
          } else {
            fail(id, loginRequested ? "login" : "auth");
          }
          break;
        case "ready":
          setAccount(kind === "codex" ? "authorized" : authorization(profileId, "authorized"));
          if (intent === "logout") {
            action({ type: "logout" });
            break;
          }
          if (intent === "login") {
            close();
            setStatus("idle");
            break;
          }
          setModels(event.models);
          setModel(event.model);
          setLevels(event.levels);
          setEffort(event.effort ?? "");
          setStatus("ready");
          break;
        case "denied":
        case "chunk":
        case "done":
          setTurns((previous) => {
            const last = previous[previous.length - 1];
            if (!last) return previous;
            const update = event.type === "chunk" ? { answer: last.answer + event.text }
              : event.type === "denied" ? { denied: true } : { reason: event.reason };
            return [...previous.slice(0, -1), { ...last, ...update }];
          });
          break;
        case "signedOut":
          close();
          setTurns([]);
          setAccount(authorization(profileId, "signedOut", true));
          setStatus("idle");
          break;
        case "download":
          setStatus("download");
      }
    };
    void invoke("agent_connect", { kind, id, events }).then(() => {
      // Close a process whose panel was dismissed before the native start returned.
      if (id !== active.current) void send(kind, id, { type: "disconnect" }).catch(() => undefined);
    }).catch((code) => fail(id, code));
  }

  function action(input: Action) {
    const id = active.current;
    if (!id) return;
    if (input.type === "disconnect") {
      close();
      setStatus("idle");
      setTurns([]);
      if (status !== "ready" && status !== "model" && status !== "prompt") check();
      return;
    }
    if (input.type === "prompt") setTurns((all) => [...all, { question: input.text, answer: "" }]);
    setStatus(input.type);
    void send(kind, id, input).catch((code) => fail(id, code));
  }

  return { account, check, status, error, turns, models, model, levels, effort, setEffort, connect, action };
}
