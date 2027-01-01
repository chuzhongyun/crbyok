import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { ControlRequestError } from "../../src/api/client";
import { RuntimeModeCard } from "../../src/features/settings/RuntimeModeCard";

const mocks = vi.hoisted(() => ({
  capture: vi.fn(), submit: vi.fn(), preview: vi.fn(), cancel: vi.fn(), open: vi.fn(), copy: vi.fn(), download: vi.fn(),
}));

vi.mock("../../src/app/native/appLifecycle", () => ({ hasNativeAppLifecycle: () => true }));
vi.mock("../../src/api/client", () => ({
  controlApi: { settingsRunModeGet: async () => ({ run_mode: "standard", active_run_mode: "standard" }) },
  openLogsDir: mocks.open, copyTextToClipboard: mocks.copy,
  ControlRequestError: class extends Error {
    constructor(message: string, public status: number) { super(message); }
  },
}));
vi.mock("../../src/api/diagnostics", () => ({
  diagnosticCapture: mocks.capture, downloadDiagnostics: mocks.download, previewDiagnostics: mocks.preview,
  submitDiagnostics: mocks.submit, cancelDiagnostics: mocks.cancel,
}));

const recent = { state: "recent", duration_ms: 0, event_count: 0, catalog_responses: 0, inference_requests: 0, local_routes: 0, model_attempts: 0, official_routes: 0, findings: ["no_traffic"] };
beforeEach(() => {
  vi.resetAllMocks();
  mocks.open.mockResolvedValue(undefined);
  mocks.capture.mockResolvedValue(recent);
  mocks.cancel.mockResolvedValue({ state: "discarded" });
  mocks.preview.mockResolvedValue({
    capture: recent, preview_id: "snapshot", sanitized_note: "[REDACTED]", destination_host: "example.invalid",
    files: [{ name: "summary.json", bytes: 100 }], source_log_count: 0, event_count: 0,
    zip_bytes: 90, warnings: [],
  });
  mocks.submit.mockResolvedValue({ report_id: "D7F3K2QX" });
});

async function preview() {
  render(<RuntimeModeCard />);
  fireEvent.click(screen.getByText("上传…"));
  expect(mocks.preview).not.toHaveBeenCalled();
  fireEvent.change(screen.getByRole("textbox"), { target: { value: "😀".repeat(2001) } });
  expect(screen.getByText("检查内容")).toBeDisabled();
  fireEvent.change(screen.getByRole("textbox"), { target: { value: "note" } });
  fireEvent.click(screen.getByText("检查内容"));
  await screen.findByText("[REDACTED]");
  expect(mocks.submit).not.toHaveBeenCalled();
}

it("opens local logs without starting an upload", async () => {
  render(<RuntimeModeCard />);
  fireEvent.click(screen.getByText(/打开日志目录|在访达中显示|在资源管理器中显示/));
  await waitFor(() => expect(mocks.open).toHaveBeenCalledOnce());
  expect(mocks.preview).not.toHaveBeenCalled();
});

it("requires confirmation and copies the receipt", async () => {
  await preview();
  fireEvent.click(screen.getByText("确认上传"));
  await screen.findByText("D7F3K2QX");
  expect(mocks.submit).toHaveBeenCalledWith("snapshot", expect.any(AbortSignal));
  fireEvent.click(screen.getByText("复制诊断码"));
  await waitFor(() => expect(mocks.copy).toHaveBeenCalledWith("D7F3K2QX"));
});

it("stops an in-flight upload through the backend", async () => {
  mocks.submit.mockImplementation(() => new Promise(() => {}));
  await preview();
  fireEvent.click(screen.getByText("确认上传"));
  fireEvent.click(screen.getByText("停止发送"));
  await waitFor(() => expect(mocks.cancel).toHaveBeenCalledWith("snapshot", "stop"));
});

it.each([[413, "诊断包过大"], [429, "上传过于频繁"]] as const)("explains %s without auto retry", async (status, text) => {
  mocks.submit.mockRejectedValue(new ControlRequestError("", status, "rejected", null, null));
  await preview();
  fireEvent.click(screen.getByText("确认上传"));
  expect(await screen.findByRole("alert")).toHaveTextContent(text);
  expect(mocks.submit).toHaveBeenCalledOnce();
});

it("isolates a reproduction, shows catalog-only findings and requires a separate upload confirmation", async () => {
  mocks.capture.mockResolvedValueOnce(recent)
    .mockResolvedValueOnce({ ...recent, state: "recording" })
    .mockResolvedValueOnce({ ...recent, state: "finished", catalog_responses: 1, findings: ["catalog_only"] });
  render(<RuntimeModeCard />);
  const start = screen.getByText("开始诊断");
  await waitFor(() => expect(start).toBeEnabled());
  fireEvent.click(start);
  fireEvent.click(start);
  expect(mocks.capture).toHaveBeenCalledTimes(2);
  expect(mocks.capture).toHaveBeenLastCalledWith("start");
  const stop = await screen.findByText("结束诊断");
  expect(screen.getByText("上传…")).toBeDisabled();
  expect(screen.getByText("导出诊断包")).toBeDisabled();
  fireEvent.click(stop);
  await screen.findByText(/已返回模型目录/);
  expect(mocks.capture).toHaveBeenLastCalledWith("stop");
  expect(mocks.preview).not.toHaveBeenCalled();
  expect(mocks.submit).not.toHaveBeenCalled();
  fireEvent.click(screen.getByText("导出诊断包"));
  await waitFor(() => expect(mocks.download).toHaveBeenCalledOnce());
  fireEvent.click(screen.getByText("清除诊断结果"));
  await screen.findByText("开始诊断");
  expect(mocks.capture).toHaveBeenLastCalledWith("discard");
});

it("restores a running capture on mount and cancels without sending", async () => {
  mocks.capture.mockResolvedValueOnce({ ...recent, state: "recording" });
  render(<RuntimeModeCard />);
  fireEvent.click(await screen.findByText("取消诊断"));
  await screen.findByText("开始诊断");
  expect(mocks.capture).toHaveBeenLastCalledWith("discard");
  expect(mocks.preview).not.toHaveBeenCalled();
  expect(mocks.submit).not.toHaveBeenCalled();
});
