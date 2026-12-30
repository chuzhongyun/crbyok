import type {
  AgentMode,
  LinkModelParams,
  LinkImageAttachment,
  PathReference,
} from "@crbyok/remote-ui";
export interface Draft {
  text: string;
  images?: LinkImageAttachment[];
  references?: PathReference[];
  mode?: AgentMode;
  model: string;
  params: LinkModelParams;
  operation?: string;
}
export const blank = (): Draft => ({ text: "", model: "", params: {} });
export const draftKey = (
  computer: string,
  workspace: string,
  sid: string | null,
) => JSON.stringify([computer, workspace, sid]);
function size(d: Draft) {
  return (
    2 *
      (d.text.length +
        (d.images ?? []).reduce((n, i) => n + i.data_b64.length, 0) +
        JSON.stringify(d.references ?? []).length +
        d.model.length +
        JSON.stringify(d.params).length) +
    512
  );
}

export class Drafts {
  private map = new Map<string, Draft>();
  private fresh = new Map<string, string>();
  private focus = new Map<string, { workspace: string; sid: string | null }>();
  constructor(private budget = 64 * 1024 * 1024) {}
  remember(route: string, workspace: string, sid: string | null) {
    this.focus.set(route, { workspace, sid });
  }
  selection(route: string) {
    return this.focus.get(route);
  }
  key(route: string, workspace: string, sid: string | null) {
    if (sid !== null) return draftKey(route, workspace, sid);
    const slot = draftKey(route, workspace, null);
    const id = this.fresh.get(slot) ?? crypto.randomUUID();
    this.fresh.set(slot, id);
    return JSON.stringify([route, workspace, null, id]);
  }
  retain(routes: Set<string>) {
    for (const route of this.focus.keys())
      if (!routes.has(route)) this.focus.delete(route);
    for (const store of [this.map, this.fresh]) {
      for (const key of store.keys())
        if (!routes.has(JSON.parse(key)[0])) store.delete(key);
    }
  }
  reset() {
    this.map.clear();
    this.fresh.clear();
    this.focus.clear();
  }
  dirty() {
    return Array.from(this.map.values()).some(
      (d) => d.text || d.images?.length || d.references?.length || d.operation,
    );
  }
  get(key: string) {
    return this.map.get(key) ?? blank();
  }
  save(key: string, draft: Draft) {
    let used = size(draft);
    for (const [other, value] of this.map)
      if (other !== key) used += size(value);
    if (used > this.budget && used > this.total()) return false;
    this.map.set(key, draft);
    return true;
  }
  private total() {
    return Array.from(this.map.values()).reduce((n, d) => n + size(d), 0);
  }
  clear(key: string) {
    this.map.delete(key);
    const [route, workspace, sid, id] = JSON.parse(key);
    const slot = draftKey(route, workspace, null);
    if (sid === null && id && this.fresh.get(slot) === id)
      this.fresh.delete(slot);
  }
}
