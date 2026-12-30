import { describe, expect, it } from "vitest";
import type { ClientRuntimePresence } from "../../src/api/generated";
import { allVisible, clientStatus, moveClient, suggestedLayout } from "../../src/shell/sidebarClients/model";

const cli = (runtimes: ClientRuntimePresence[], enabled = false) =>
  clientStatus({ data: { runtimes, enabled, config_state: enabled ? "applied" : "not_taken_over" } });
const inactive = clientStatus({ data: { integration: "disabled", settings_applied: false } });

describe("sidebar recommendations", () => {
  it("ignores stale CLI configuration and isolated Claude Desktop", () => {
    const codex = cli([{ kind: "cli", installed: true, label: "Codex", note: "config_only" }]);
    const claude_code = cli([
      { kind: "desktop", installed: true, label: "Claude", note: "claude_desktop_isolation_hint" },
    ]);
    expect(codex.detection).toBe("config");
    expect(claude_code.detection).toBe("missing");
    expect(suggestedLayout({ cursor: inactive, codex, claude_code })).toEqual(allVisible());
    const cursor = clientStatus({
      data: { integration: "disabled", cursor_running: true, settings_applied: false },
    });
    expect(suggestedLayout({ cursor, codex, claude_code }).map((item) => item.visible)).toEqual([
      true,
      false,
      false,
      false,
    ]);
  });

  it("recommends applied clients, independent Claude Desktop status, and shared Codex desktops", () => {
    const codex = cli([{ kind: "desktop", installed: true, label: "Codex", note: "desktop_shared_config" }]);
    const claudeCode = cli([], false);
    const claudeDesktop = clientStatus({ data: { installed: true, enabled: true, config_state: "applied" } });
    expect(suggestedLayout({ cursor: inactive, codex, claude_code: claudeCode,claude_desktop:claudeDesktop }).map((item) => item.visible)).toEqual([false,true,false,true]);
    expect(clientStatus({ data: { integration: "enabling", settings_applied: false } }).attention).toBe(true);
    expect(clientStatus({ isError: true }).detection).toBe("failed");
  });

  it("moves hidden items without changing the original layout", () => {
    const items = allVisible();
    items[2].visible = false;
    expect(moveClient(items, 2, 0)).toEqual([items[2], items[0], items[1],items[3]]);
    expect(items[0].client).toBe("cursor");
  });
});
