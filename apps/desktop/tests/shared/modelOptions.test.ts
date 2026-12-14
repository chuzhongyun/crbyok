import { describe, expect, it } from "vitest";
import type { Model, OverviewObservedModel, PluginDescriptor } from "../../src/api/generated";
import { buildModelSelectOptions } from "../../src/shared/utils/modelOptions";

const models = [
  {
    id: "model-called",
    model_id: "claude-sonnet-4",
    display_name: "Claude Sonnet 4",
    type: "anthropic",
    base_url: "https://api.anthropic.com",
    group_name: "Anthropic",
  },
  {
    id: "model-unused",
    model_id: "gpt-unused",
    display_name: "Unused GPT",
    type: "openai",
    base_url: "https://api.openai.com",
    group_name: "OpenAI",
  },
] as Model[];

const plugins = [
  {
    id: "magpie-dumate",
    name: "百度搭子 DuMate",
    icon: "",
    providers: [
      {
        id: "dumate",
        displayName: { "zh-CN": "百度搭子 DuMate" },
        configured: true,
        models: [
          { id: "plugin:magpie-dumate/dumate/glm-53", displayName: "glm-53", enabled: true, icon: "" },
          { id: "plugin:magpie-dumate/dumate/never-used", displayName: "never-used", enabled: true, icon: "" },
        ],
      },
    ],
  },
] as unknown as PluginDescriptor[];

const observed: OverviewObservedModel[] = [
  {
    model_hash: "model-called",
    model_id: "claude-sonnet-4",
    display_name: "Claude Sonnet 4",
    provider_type: "anthropic",
    provider_url: "https://api.anthropic.com",
  },
  {
    model_hash: "plugin:magpie-dumate/dumate/glm-53",
    model_id: "glm-53",
    display_name: "glm-53",
    provider_type: "plugin",
    provider_url: "plugin://magpie-dumate/dumate",
  },
  {
    model_hash: "plugin:removed-plugin/p/legacy-model",
    model_id: "legacy-model",
    display_name: "Legacy Plugin Model",
    provider_type: "plugin",
    provider_url: "plugin://removed-plugin/p",
  },
  {
    model_hash: "deleted-provider-model",
    model_id: "gpt-5",
    display_name: "Old Relay GPT",
    provider_type: "openai",
    provider_url: "https://relay.example.com/v1/responses",
  },
  {
    model_hash: "cursor-official-auto",
    model_id: "auto",
    display_name: "Auto",
    provider_type: "cursor-official",
    provider_url: "https://api2.cursor.sh",
  },
];

describe("buildModelSelectOptions", () => {
  it("excludes never-called models when onlyObserved is true and groups removed channels by original source", () => {
    const options = buildModelSelectOptions({
      models,
      plugins,
      locale: "zh-CN",
      leading: [{ value: "", label: "全部模型", group: "Cursor" }],
      observedModels: observed,
      onlyObserved: true,
    });

    expect(options.map((o) => o.value)).toEqual([
      "",
      "model-called",
      "plugin:magpie-dumate/dumate/glm-53",
      "plugin:removed-plugin/p/legacy-model",
      "deleted-provider-model",
      "cursor-official-auto",
    ]);
    expect(options.find((o) => o.value === "model-called")?.group).toBe("Anthropic");
    expect(options.find((o) => o.value === "plugin:magpie-dumate/dumate/glm-53")?.group).toBe("百度搭子 DuMate");
    expect(options.find((o) => o.value === "plugin:removed-plugin/p/legacy-model")?.group).toBe("removed-plugin（已移除）");
    expect(options.find((o) => o.value === "deleted-provider-model")?.group).toBe("relay.example.com（已移除）");
    expect(options.find((o) => o.value === "cursor-official-auto")?.group).toBe("Cursor 官方");
  });

  it("hides removed models/plugins that were only tested, while keeping active tested models and removed called models", () => {
    const options = buildModelSelectOptions({
      models,
      plugins,
      locale: "zh-CN",
      leading: [{ value: "", label: "全部模型", group: "Cursor" }],
      observedModels: [
        // Still configured built-in model, only tested -> keep
        {
          model_hash: "model-called",
          model_id: "claude-sonnet-4",
          display_name: "Claude Sonnet 4",
          provider_type: "anthropic",
          provider_url: "https://api.anthropic.com",
          test_only: true,
        },
        // Still installed plugin model, only tested -> keep
        {
          model_hash: "plugin:magpie-dumate/dumate/glm-53",
          model_id: "glm-53",
          display_name: "glm-53",
          provider_type: "plugin",
          provider_url: "plugin://magpie-dumate/dumate",
          test_only: true,
        },
        // Removed plugin model, only tested -> hide
        {
          model_hash: "plugin:community.opencode/p/big-pickle",
          model_id: "big-pickle",
          display_name: "Big Pickle",
          provider_type: "plugin",
          provider_url: "plugin://community.opencode/p",
          test_only: true,
        },
        // Removed built-in model, only tested -> hide
        {
          model_hash: "removed-tested-only",
          model_id: "gpt-test",
          display_name: "Removed Tested Only",
          provider_type: "openai",
          provider_url: "https://relay.example.com/v1/responses",
          test_only: true,
        },
        // Removed plugin model with real calls -> keep
        {
          model_hash: "plugin:community.opencode/p/real-used",
          model_id: "real-used",
          display_name: "Real Used Model",
          provider_type: "plugin",
          provider_url: "plugin://community.opencode/p",
          test_only: false,
        },
      ],
      onlyObserved: true,
    });

    expect(options.map((o) => o.value)).toEqual([
      "",
      "model-called",
      "plugin:magpie-dumate/dumate/glm-53",
      "plugin:community.opencode/p/real-used",
    ]);
  });

  it("respects plugin master switch and customName group override when listing active models", () => {
    const customPlugins = [
      {
        ...plugins[0],
        name: "我的百度搭子",
        defaultName: "百度搭子 DuMate",
        customName: "我的百度搭子",
        enabled: true,
      },
      {
        id: "disabled-plugin",
        name: "已停用插件",
        defaultName: "已停用插件",
        enabled: false,
        icon: "",
        providers: [
          {
            id: "p",
            displayName: { "zh-CN": "已停用供应商" },
            configured: true,
            models: [
              { id: "plugin:disabled-plugin/p/m1", displayName: "m1", enabled: true, icon: "" },
            ],
          },
        ],
      },
    ] as unknown as PluginDescriptor[];

    const options = buildModelSelectOptions({
      models: [],
      plugins: customPlugins,
      locale: "zh-CN",
    });

    expect(options.map((o) => o.value)).toEqual([
      "plugin:magpie-dumate/dumate/glm-53",
      "plugin:magpie-dumate/dumate/never-used",
    ]);
    expect(options[0].group).toBe("我的百度搭子");
  });

  it("filters built-in and plugin models by target HarnessClient while preserving fallbackValue", () => {
    const scopedModels = [
      { ...models[0], visible_clients: ["cursor", "claude_code"] },
      { ...models[1], visible_clients: ["codex"] },
    ] as Model[];
    const scopedPlugins = [
      { ...plugins[0], enabled: true, enabledClients: ["codex"] },
    ] as unknown as PluginDescriptor[];

    const codexOptions = buildModelSelectOptions({
      models: scopedModels,
      plugins: scopedPlugins,
      locale: "zh-CN",
      client: "codex",
      fallbackValue: "model-called",
      fallbackGroup: "Codex",
    });
    expect(codexOptions.map((o) => o.value)).toEqual([
      "model-unused",
      "plugin:magpie-dumate/dumate/glm-53",
      "plugin:magpie-dumate/dumate/never-used",
      "model-called",
    ]);

    const claudeOptions = buildModelSelectOptions({
      models: scopedModels,
      plugins: scopedPlugins,
      locale: "zh-CN",
      client: "claude_code",
    });
    expect(claudeOptions.map((o) => o.value)).toEqual(["model-called"]);
  });
});
