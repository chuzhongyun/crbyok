import { MemoryRouter } from "react-router-dom";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { PluginModelDescriptor, PluginProviderDescriptor } from "../../src/api/generated";
import { ModelSettingsModal } from "../../src/features/models/ModelSettingsModal";
import { TooltipProvider } from "../../src/ui/Tooltip";
import { ModelChipSelector } from "../../src/features/providers/models/ModelChipSelector";

const models: PluginModelDescriptor[] = [
  {
    id: "plugin:demo/workbuddy/deepseek-v4.1-flash",
    pluginId: "demo",
    pluginName: "WorkBuddy",
    providerId: "workbuddy",
    modelId: "deepseek-v4.1-flash",
    displayName: "DeepSeek-V4.1-Flash",
    description: null,
    icon: "",
    providerType: "openai",
    maxOutputTokens: 16_384,
    images: false,
    enabled: true,
  },
  {
    id: "plugin:demo/workbuddy/hy4-flash-free",
    pluginId: "demo",
    pluginName: "WorkBuddy",
    providerId: "workbuddy",
    modelId: "hy4-flash-free",
    displayName: "Hy4 flash (FREE)",
    description: "免费模型",
    icon: "",
    providerType: "openai",
    maxOutputTokens: 8_192,
    images: false,
    enabled: false,
  },
  {
    id: "plugin:demo/workbuddy/claude-sonnet-4",
    pluginId: "demo",
    pluginName: "WorkBuddy",
    providerId: "workbuddy",
    modelId: "claude-sonnet-4",
    displayName: "Claude Sonnet 4",
    description: null,
    icon: "",
    providerType: "openai",
    maxOutputTokens: 16_384,
    images: true,
    enabled: false,
  },
];

const provider: PluginProviderDescriptor = {
  id: "workbuddy",
  pluginId: "demo",
  displayName: "WorkBuddy",
  description: null,
  providerType: "openai",
  resourceType: "workbuddy-account",
  hasModels: true,
  configured: true,
  models,
};

describe("ModelChipSelector", () => {
  it("opens model settings, filters images, and never includes them in chat tests", () => {
    const open = vi.fn();
    const batch = vi.fn();
    const image = { ...models[1], enabled: true, imageGeneration: true, supportsImageGeneration: true };
    render(
      <ModelChipSelector provider={{ ...provider, models: [models[0], image] }}
        busy={false} syncing={false} testingIds={new Set()} testResults={new Map()}
        onToggleModel={vi.fn()} onSetAllEnabled={vi.fn()} onSyncModels={vi.fn()}
        onOpenModelSettings={open} onTestModel={vi.fn()} onTestAllEnabled={batch} onCancelAllTests={vi.fn()} />,
    );
    fireEvent.click(screen.getByRole("button", { name: "模型设置" }));
    expect(open).toHaveBeenCalledOnce();
    fireEvent.click(screen.getByRole("button", { name: "测试已启用" }));
    expect(batch).toHaveBeenCalledWith([models[0]]);
    fireEvent.click(screen.getByRole("button", { name: "生图模型" }));
    expect(screen.queryByText(models[0].displayName)).not.toBeInTheDocument();
    expect(screen.getByText(image.displayName)).toBeInTheDocument();
  });

  it("requires explicit plugin generation support and saves the selected model", () => {
    const save = vi.fn();
    const model = { ...models[0], supportsImageGeneration: true };
    render(
      <MemoryRouter><TooltipProvider>
        <ModelSettingsModal open plugin={{ ...provider, models: [models[2], model] }}
          saving={false} onClose={vi.fn()} onSaveModel={save} onTestModel={vi.fn()} />
      </TooltipProvider></MemoryRouter>,
    );
    expect(screen.getByRole("button", { name: "图片生成模型" })).toBeDisabled();
    fireEvent.click(screen.getByRole("tab", { name: model.displayName }));
    fireEvent.click(screen.getByRole("button", { name: "图片生成模型" }));
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
    expect(save).toHaveBeenCalledWith({
      modelId: model.modelId, displayName: model.displayName, enabled: true, imageGeneration: true,
    });
  });

  it("filters by selected/free/search and dispatches toggle, batch, and sync callbacks", () => {
    const onToggleModel = vi.fn();
    const onSetAllEnabled = vi.fn();
    const onSyncModels = vi.fn();

    render(
      <ModelChipSelector
        provider={provider}
        busy={false}
        syncing={false}
        testingIds={new Set()}
        testResults={new Map()}
        onToggleModel={onToggleModel}
        onSetAllEnabled={onSetAllEnabled}
        onSyncModels={onSyncModels}
        onTestModel={vi.fn()}
        onTestAllEnabled={vi.fn()}
        onCancelAllTests={vi.fn()}
      />,
    );

    expect(screen.getByText("DeepSeek-V4.1-Flash")).toBeInTheDocument();
    expect(screen.getByText("Hy4 flash (FREE)")).toBeInTheDocument();
    expect(screen.getByText("Claude Sonnet 4")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "仅所选 (1)" }));
    expect(screen.getByText("DeepSeek-V4.1-Flash")).toBeInTheDocument();
    expect(screen.queryByText("Claude Sonnet 4")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "免费 (1)" }));
    expect(screen.getByText("Hy4 flash (FREE)")).toBeInTheDocument();
    expect(screen.queryByText("DeepSeek-V4.1-Flash")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "全部 (3)" }));
    fireEvent.change(screen.getByPlaceholderText("搜索模型…"), { target: { value: "claude" } });
    expect(screen.getByText("Claude Sonnet 4")).toBeInTheDocument();
    expect(screen.queryByText("DeepSeek-V4.1-Flash")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Claude Sonnet 4" }));
    expect(onToggleModel).toHaveBeenCalledWith(models[2], true);

    fireEvent.click(screen.getByRole("button", { name: "全选" }));
    expect(onSetAllEnabled).toHaveBeenCalledWith(true);

    fireEvent.click(screen.getByRole("button", { name: "全不选" }));
    expect(onSetAllEnabled).toHaveBeenCalledWith(false);

    fireEvent.click(screen.getByRole("button", { name: "同步模型" }));
    expect(onSyncModels).toHaveBeenCalledTimes(1);
  });
});
