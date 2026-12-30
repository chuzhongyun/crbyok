import type {
  HarnessClient,
  Provider,
  ProviderInput,
  ProviderModel,
  ProviderModelInput,
  RoutingGroup,
} from "../../api/generated";
import { experience, localKey } from "../../app/experience";
export type Change =
  | { kind: "display"; id: string; client: HarnessClient; before?: boolean; after: boolean }
  | {
      kind: "clients";
      id: string;
      provider: string;
      plugin?: string;
      before?: HarnessClient[] | null;
      after: HarnessClient[];
    }
  | { kind: "group"; before: RoutingGroup; after: RoutingGroup }
  | { kind: "deleted-group"; value: RoutingGroup }
  | { kind: "deleted-provider"; value: ProviderInput; id: string }
  | { kind: "deleted-models"; provider: string; models: ProviderModelInput[] }
  | { kind: "ignore"; before: string; after: string };
export type Entry = { id: string; time: number; title: string; trash: boolean; change?: Change };
export function safeGroup(g: RoutingGroup): RoutingGroup {
  const { note: _, ...policy } = g.policy ?? {};
  return { ...g, policy };
}
export function safeModel(m: ProviderModel): ProviderModelInput {
  const {
    model_id,
    display_name,
    visible_clients,
    image_generation,
    context_window_tokens,
    reasoning_effort,
    max_completion_tokens,
    anthropic_max_tokens,
    anthropic_thinking_effort,
    thinking_budget_tokens,
    preset_context,
    preset_effort,
    preset_fast,
    supported_reasoning_levels,
  } = m;
  return {
    model_id,
    display_name,
    visible_clients,
    image_generation,
    context_window_tokens,
    reasoning_effort,
    max_completion_tokens,
    anthropic_max_tokens,
    anthropic_thinking_effort,
    thinking_budget_tokens,
    preset_context,
    preset_effort,
    preset_fast,
    supported_reasoning_levels,
  };
}
export function safeProvider(p: Provider): ProviderInput {
  const { type, name, enabled_clients } = p;
  const url = URL.canParse(p.base_url) ? new URL(p.base_url) : null;
  return {
    type,
    name,
    enabled_clients,
    enabled: false,
    base_url: url?.origin ?? "",
    models: p.models.map(safeModel),
  };
}
const size = (data: unknown) => new Blob([JSON.stringify(data)]).size;
function expired(e: Entry, days: number, now: number) {
  return days > 0 && now - e.time >= days * 86400000;
}

export function historyRows(list: Entry[], trash: boolean, now: number, policy = experience()) {
  return list.filter((e) => trash ? e.trash : !expired(e, policy.keepLog, now));
}

export function retained(list: Entry[], now: number, policy = experience()) {
  const expiredTrash = list.filter((e) => e.trash && expired(e, policy.keepTrash, now));
  const rows = expiredTrash.length ? purge(list, expiredTrash.map((e) => e.id)) : list;
  const keep = rows
    .filter((e) => e.trash || !expired(e, policy.keepLog, now))
    .map((e) => (!e.trash && expired(e, policy.keepUndo, now) ? { ...e, change: undefined } : { ...e }));
  let bytes = size(keep);
  for (let i = keep.length - 1; i >= 0 && bytes > policy.maxMB * 1048576; i--) {
    const row = keep[i];
    if (row.trash || policy.cleanup === "manual") continue;
    const old = size(row);
    if (policy.keepLog && policy.cleanup === "oldest" && (!row.change || policy.keepUndo > 0)) {
      keep.splice(i, 1);
      bytes -= old;
    } else if (policy.keepUndo && row.change) {
      row.change = undefined;
      bytes -= old - size(row);
    }
  }
  return keep;
}
// A single read-write transaction serializes concurrent changes across windows.
export function journal(edit?: (all: Entry[]) => Entry[]): Promise<Entry[]> {
  return new Promise((resolve, reject) => {
    const db = indexedDB.open(localKey("history"), 1);
    db.onupgradeneeded = () => db.result.createObjectStore("entries");
    db.onerror = () => reject(db.error);
    db.onsuccess = () => {
      const conn = db.result,
        tx = conn.transaction("entries", "readwrite"),
        store = tx.objectStore("entries");
      const read = store.get("all");
      let list: Entry[] = [];
      read.onsuccess = () => {
        const kept = retained(read.result ?? [], Date.now());
        list = edit ? retained(edit(kept), Date.now()) : kept;
        store.put(list, "all");
      };
      tx.oncomplete = () => {
        conn.close();
        resolve(list);
      };
      tx.onabort = () => {
        conn.close();
        reject(tx.error);
      };
    };
  });
}
export function record(title: string, change?: Change) {
  const row = {
    title,
    change,
    trash: !!change?.kind.startsWith("deleted-"),
    id: crypto.randomUUID(),
    time: Date.now(),
  };
  return journal((list) => [row, ...list])
    .then((rows) => {
      if (change && !row.trash && rows.some((e) => e.id === row.id && e.change)) {
        window.dispatchEvent(new CustomEvent("history-undo", { detail: { id: row.id, title } }));
      }
      return rows;
    })
    .catch(() => {
      window.dispatchEvent(new Event("history-write-failed"));
      return [];
    });
}
export function purge(list: Entry[], ids: string[]) {
  const targets = new Set(ids);
  const deleted = new Set(
    list.flatMap((e) => (targets.has(e.id) && e.change?.kind === "deleted-group" ? [e.change.value.id] : [])),
  );
  // Removing a recoverable item destroys its snapshot, not the operation summary.
  return list
    .filter((e) => e.trash || !targets.has(e.id))
    .map((e) => {
      if (targets.has(e.id)) return { ...e, trash: false, change: undefined };
      return e.change?.kind === "group" && deleted.has(e.change.before.id) ? { ...e, change: undefined } : e;
    });
}
