export function destination(path: string, fields: Record<string, string | undefined> = {}) {
  const [base, query] = path.split("?");
  const params = new URLSearchParams(query);
  for (const [key, value] of Object.entries(fields)) {
    if (value) params.set(key, value);
    else params.delete(key);
  }
  return params.size ? base + "?" + params : base;
}

export const cursorPage = (tab: string, focus?: string) => destination("/harness/cursor", { tab, focus });
export const settingsPage = (section: string, focus?: string) => destination("/settings", { section, focus });
export const groupPage = (group?: string, tab?: string, focus?: string) =>
  destination("/routing-groups", { group, tab, focus });
export const providerPage = (provider: string, tab = "connection") => destination("/providers", { provider, tab });
export const pluginPage = (plugin: string) => destination("/providers", { plugin, tab: "accounts" });

export function objectKey(path: string, search: string) {
  const params = new URLSearchParams(search);
  return JSON.stringify([
    path,
    ...["group", "provider", "plugin", "model", "new", "join"].map((k) => params.get(k)),
  ]);
}
