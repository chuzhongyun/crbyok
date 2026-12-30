import type { LinkSessionSummary, LinkWorkspace } from "@crbyok/remote-ui";

export function project(roots: LinkWorkspace[], selected: string) {
  if (!selected) return roots[0]?.path ?? "";
  return roots.some((w) => w.path === selected) ? selected : "";
}

export function belongs(row: LinkSessionSummary, workspace: string) {
  return (
    row.client === "cursor" &&
    !!workspace &&
    (row.workspace_path === workspace ||
      !!row.workspace_paths?.includes(workspace))
  );
}
