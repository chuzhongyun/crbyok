import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiScopeProvider } from "../../src/app/ApiScope";
import { controlApi } from "../../src/api/client";
import { ClientEditorModal } from "../../src/shell/sidebarClients/ClientEditorModal";
import { allVisible, type ClientStatuses } from "../../src/shell/sidebarClients/model";

function setup(firstRun = false) {
  const cache = new QueryClient();
  const statuses: ClientStatuses = {
    cursor: { detection: "detected", taken: true, attention: false },
    codex: { detection: "missing", taken: false, attention: false },
    claude_code: { detection: firstRun ? "checking" : "missing", taken: false, attention: false },
    claude_desktop: { detection: "missing", taken: false, attention: false },
  };
  const save = vi
    .spyOn(controlApi, "settingsSidebarClientsUpdate")
    .mockImplementation(async ({ items }) => ({ pending: false, items }));
  const onSaved = vi.fn();
  const onDismiss = vi.fn();
  const tree = () => (
    <QueryClientProvider client={cache}>
      <ApiScopeProvider instanceId="sidebar">
        <ClientEditorModal
          settings={{ pending: firstRun, items: allVisible() }}
          statuses={statuses}
          onSaved={onSaved}
          onDismiss={onDismiss}
          onManage={vi.fn()}
        />
      </ApiScopeProvider>
    </QueryClientProvider>
  );
  const view = render(tree());
  return { save, onSaved, onDismiss, statuses, refresh: () => view.rerender(tree()) };
}

function click(name: string) {
  fireEvent.click(screen.getByRole("button", { name }));
}

describe("client selection", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("leaves a manually changed selection alone after late detection", async () => {
    const { save, statuses, refresh, onSaved } = setup(true);
    fireEvent.click(screen.getByLabelText("Claude Code"));
    statuses.claude_code.detection = "detected";
    refresh();
    expect(screen.getByLabelText("Claude Code")).not.toBeChecked();
    expect(screen.getByLabelText("Codex")).toBeChecked();
    click("保存");
    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
    expect(save.mock.calls[0][0].items.map((i) => i.visible)).toEqual([true, true, false,true]);
  });

  it("requires confirmation to hide active clients and preserves chosen order", async () => {
    const { save, onSaved } = setup();
    click("上移 Codex");
    fireEvent.click(screen.getByLabelText("Cursor"));
    click("保存");
    expect(save).not.toHaveBeenCalled();
    expect(screen.getByRole("alert")).toHaveTextContent("隐藏入口不会停止接管");
    click("仍然隐藏");
    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
    expect(save.mock.calls[0][0].items).toEqual([
      allVisible()[1],
      { client: "cursor", visible: false },
      allVisible()[2],
      allVisible()[3],
    ]);
  });

  it("cancels keyboard edits without writing settings", () => {
    const { save, onDismiss } = setup();
    click("下移 Cursor");
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onDismiss).toHaveBeenCalledOnce();
    expect(save).not.toHaveBeenCalled();
  });

  it("keeps the draft when writing fails and allows a retry", async () => {
    const { save, onSaved } = setup();
    save.mockRejectedValueOnce(new Error("offline"));
    vi.spyOn(controlApi, "settingsSidebarClientsGet").mockResolvedValue({ pending: false, items: allVisible() });
    fireEvent.click(screen.getByLabelText("Codex"));
    click("保存");
    expect(await screen.findByRole("alert")).toHaveTextContent("未能保存");
    expect(screen.getByLabelText("Codex")).not.toBeChecked();
    click("保存");
    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
  });
});
