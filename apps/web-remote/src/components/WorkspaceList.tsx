import { tr } from "../i18n";
import type { LinkWorkspace } from "@crbyok/remote-ui";
export function WorkspaceList({
  roots,
  current,
  pick,
}: {
  roots: LinkWorkspace[];
  current: string;
  pick: (path: string) => void;
}) {
  return (
    <nav aria-label={tr("项目")}>
      {roots.map((w) => (
        <button
          type="button"
          key={w.path}
          aria-current={w.path === current}
          onClick={() => pick(w.path)}
        >
          <strong>{w.name || tr("工作区")}</strong>
          <small>{w.path}</small>
        </button>
      ))}
    </nav>
  );
}
