// A desktop-only preview. Never hydrate the query cache or authorize actions from it.
const scope = (window as Window & { __previewScope?: string }).__previewScope;
const key = "crbyok:preview:" + scope;
const route = /^\/(usage|api-service|history|trash|directory|discovery|calls|routing-groups|models|providers|remote|plugins|settings|harness\/(cursor|codex|claude-code|claude-desktop))?$/;

type Preview = { path?: string; clients?: string[]; month?: number[] };

function read(): Preview {
  if (!scope) return {};
  try {
    const { path, clients, month } = JSON.parse(localStorage.getItem(key) || "{}");
    return {
      path: typeof path === "string" && route.test(path) ? path : undefined,
      clients: Array.isArray(clients) ? clients.slice(0, 4) : undefined,
      month: Array.isArray(month) && month.length >= 5 && month.length <= 37
        && month.every(Number.isSafeInteger) && month[0] <= Date.now()
        && Date.now() - month[0] < 7 * 86400000 ? month : undefined,
    };
  } catch {
    return {};
  }
}

export const preview = read();

let suppressMonth = false;
export function suppressUsagePreview(suppress: boolean) {
  suppressMonth = suppress;
  if (suppress) remember({ month: undefined });
}

export function remember(change: Preview) {
  if (!scope || (suppressMonth && change.month) || (change.path && !route.test(change.path))) return;
  Object.assign(preview, change);
  try {
    localStorage.setItem(key, JSON.stringify(preview));
  } catch {
    // Storage may be disabled. The live data path is independent.
  }
}
