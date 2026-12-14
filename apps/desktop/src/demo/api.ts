import cursorCompatibility from "../../../../protocols/cursor/compatibility.json";
import {
  CONTROL_API_V2_PREFIX,
  CONTROL_PROTOCOL_VERSION,
  CONTROL_SCHEMA_HASH,
  type CallSummary,
  type ClaudeCodeHarnessConfig,
  type ClaudeCodeHarnessStatus,
  type CodexHarnessConfig,
  type CodexHarnessStatus,
  type CursorHarnessStatus,
  type CursorSelfTestInput,
  type CursorSelfTestReport,
  type ExternalApiSettings,
  type ExternalApiSettingsInput,
  type Model,
  type Overview,
  type OverviewTokenUsageBucket,
  type ProxySettings,
  type ProxySettingsInput,
  type QuotaStatus,
  type RunModeSettings,
  type StatisticsStorage,
  type StorageJob,
  type TabSettings,
} from "../api/generated";

const FIXED_NOW = Date.UTC(2026, 7, 27, 8, 0, 0);
const DEMO_REVISION = "demo-revision-v2";

const models: Model[] = [
  createModel({ hash: "mock-claude-sonnet", order: 1, name: "Claude Sonnet 4", type: "anthropic", url: "https://api.anthropic.com", modelId: "claude-sonnet-4-20250514" }),
  createModel({ hash: "mock-claude-opus", order: 2, name: "Claude Opus 4", type: "anthropic", url: "https://api.anthropic.com", modelId: "claude-opus-4-20250514" }),
  createModel({ hash: "mock-gpt", order: 3, name: "GPT-5.2", type: "openai", url: "https://api.openai.com", modelId: "gpt-5.2" }),
  createModel({ hash: "mock-o3", order: 4, name: "o3", type: "openai", url: "https://api.openai.com", modelId: "o3" }),
  createModel({ hash: "mock-deepseek-v3", order: 5, name: "DeepSeek V3.2", type: "openai", url: "https://api.deepseek.com", modelId: "deepseek-chat", endpoint: "/v1/chat/completions" }),
  createModel({ hash: "mock-deepseek-r1", order: 6, name: "DeepSeek R1", type: "openai", url: "https://api.deepseek.com", modelId: "deepseek-reasoner", endpoint: "/v1/chat/completions" }),
];

const calls: CallSummary[] = Array.from({ length: 24 }, (_, index) => {
  const model = models[index % models.length];
  const failed = index === 7 || index === 19;
  return {
    call_kind: "provider_llm",
    route: "local_byok",
    call_id: `mock-call-${String(index + 1).padStart(3, "0")}`,
    run_id: `mock-run-${Math.floor(index / 3) + 1}`,
    conversation_id: `mock-conversation-${Math.floor(index / 4) + 1}`,
    provider_call_index: index + 1,
    model_hash: model.id,
    provider_type: model.type,
    provider_url: model.base_url,
    request_type: model.type === "anthropic" ? "messages" : "responses",
    request_url: model.type === "anthropic" ? `${model.base_url}/v1/messages` : `${model.base_url}${model.openai_endpoint}`,
    model_id: model.model_id,
    display_name: model.display_name,
    reasoning_effort: index % 2 === 0 ? "high" : null,
    fast: index % 3 === 0,
    status: failed ? "error" : "success",
    finish_reason: failed ? null : "stop",
    created_at_ms: FIXED_NOW - index * 3 * 60_000,
    request_started_at_ms: null,
    response_headers_at_ms: null,
    first_event_at_ms: null,
    first_text_at_ms: null,
    first_valid_response_at_ms: null,
    finished_at_ms: null,
    queue_ms: 4,
    ttfb_ms: 210 + index * 13,
    ttfr_ms: 290 + index * 15,
    ttft_ms: 370 + index * 17,
    duration_ms: failed ? 812 : 1_420 + index * 71,
    input_tokens: 4_800 + index * 337,
    output_tokens: failed ? 0 : 820 + index * 43,
    total_tokens: failed ? 4_800 + index * 337 : 5_620 + index * 380,
    cache_read_tokens: 3_100 + index * 251,
    cache_write_tokens: 320 + index * 19,
    reasoning_tokens: index % 2 === 0 ? 420 + index * 11 : null,
    message_count: 14 + (index % 8),
    tool_count: 3 + (index % 5),
    request_bytes: 8_426,
    response_bytes: 1_240,
    stream_event_count: 18,
    http_status: failed ? 429 : 200,
    error_kind: failed ? "provider_rate_limit" : null,
    error_message: failed ? "Mock provider rate limit" : null,
    detailed: true,
  };
});

let harnessStatus: CursorHarnessStatus = {
  platform: "macos",
  cursor_version: cursorCompatibility.max_version,
  compatibility: "in_range",
  compatibility_min_version: cursorCompatibility.min_version,
  compatibility_max_version: cursorCompatibility.max_version,
  ca: "ready",
  configured_models: models.length,
  enabled_models: models.length,
  integration: "enabled",
  settings_applied: true,
  auto_update_enabled: true,
  proxy_url: "http://127.0.0.1:54321",
  ca_install_command: null,
  public_tab_outage_count: 0,
};

let codexHarnessStatus: CodexHarnessStatus = {
  enabled: false,
  config_state: "not_taken_over",
  config_path: "~/.codex/config.toml",
  base_url: "http://127.0.0.1:52690/harness/codex/v1",
  has_token: false,
  resolved_model_public_id: "api.openai.com/gpt-5.2",
  conflict_detail: null,
  runtimes: [
    { kind: "cli", label: "Codex CLI", installed: true, version: "codex-cli 0.28.0", path: "/opt/homebrew/bin/codex", note: null },
    { kind: "desktop", label: "Codex App", installed: true, version: null, path: "/Applications/Codex.app", note: "desktop_shared_config" },
    { kind: "extension", label: "Codex IDE Extension", installed: false, version: null, path: null, note: null },
  ],
  config: {
    default_model_id: "mock-gpt",
    reasoning_effort: "high",
  },
};

let claudeCodeHarnessStatus: ClaudeCodeHarnessStatus = {
  enabled: false,
  config_state: "not_taken_over",
  config_path: "~/.claude/settings.json",
  onboarding_path: "~/.claude.json",
  base_url: "http://127.0.0.1:52690/harness/claude-code",
  has_token: false,
  resolved_default_model_public_id: "api.anthropic.com/claude-sonnet-4-20250514",
  conflict_detail: null,
  runtimes: [
    { kind: "cli", label: "Claude Code CLI", installed: true, version: "2.1.0 (Claude Code)", path: "/opt/homebrew/bin/claude", note: null },
    { kind: "desktop", label: "Claude Desktop", installed: false, version: null, path: null, note: "claude_desktop_isolation_hint" },
    { kind: "extension", label: "Claude Code IDE Extension", installed: true, version: "2.1.0", path: "~/.vscode/extensions/anthropic.claude-code-2.1.0", note: null },
  ],
  config: {
    default_model_id: "mock-claude-sonnet",
    opus_model_id: "mock-claude-opus",
    sonnet_model_id: "mock-claude-sonnet",
    haiku_model_id: null,
    skip_onboarding: true,
  },
};

let runMode: RunModeSettings = { run_mode: "standard", active_run_mode: "standard", restart_required: false };
let pricingSettings = { enabled: false, input_per_million: 5, output_per_million: 25, cache_read_per_million: 0.5, cache_write_per_million: 6.25 };
let detailed = true;
let portSettings = { proxy_port: 0, service_port: 0 };
let externalApiSettings: ExternalApiSettings = { enabled: false, has_secret: false };
let proxySettings: ProxySettings = { mode: "default", address: "", auth_enabled: false, username: "", has_secret: false };
let tabSettings: TabSettings = { mode: "direct", address: "" };
let defaultHeadersSettings = {
  enabled: false,
  headers: {} as Record<string, string>,
  provider_scope: "custom_only" as "custom_only" | "plugin_only" | "all" | "none",
};
let demoRedactionSettings = {
  enabled: false,
  record_audit_log: true,
  mask_secrets: true,
  mask_personal: false,
  shape_secrets: false,
  custom_words: [] as string[],
  custom_words_ignore_case: false,
  custom_words_whole_word: false,
  custom_rules: [] as Array<{ label: string; prefix: string; regex: string }>,
  allowlist: [] as string[],
  actions: {} as Record<string, "mask" | "warn" | "block">,
  unmasked_providers: [] as string[],
  sensitive_route_model_id: null as string | null,
  local_model_enabled: false,
  local_model_min_score: 0.8,
};
let demoRedactionLocalModel = {
  model_id: "astrlink-guard",
  state: "not_downloaded" as "not_downloaded" | "downloading" | "ready" | "error",
  downloaded_bytes: 0,
  total_bytes: 38_958_270,
  loaded: false,
  error: null as string | null,
};
let demoCursorErrorSettings = {
  localize_enabled: true,
  interface_locale: "en-US" as "zh-CN" | "en-US" | "pt-BR",
};
let storage: StatisticsStorage = { call_count: calls.length, trace_count: calls.length };
let quota: QuotaStatus = {
  enabled: true,
  configured_limit_bytes: 4 * 1024 * 1024 * 1024,
  limit_bytes: 4 * 1024 * 1024 * 1024,
  used_bytes: 148 * 1024 * 1024,
  object_bytes: 12 * 1024 * 1024,
  cache_bytes: 28 * 1024 * 1024,
  database_bytes: 108 * 1024 * 1024,
  free_bytes: 120 * 1024 * 1024 * 1024,
  suggested_limit_bytes: 4 * 1024 * 1024 * 1024,
  level: "normal",
};
const demoJobs: StorageJob[] = [];

export function installDemoApi() {
  const nativeFetch = window.fetch.bind(window);

  window.fetch = async (input, init) => {
    const requestUrl = input instanceof Request ? input.url : input instanceof URL ? input.href : input;
    const url = new URL(requestUrl, window.location.href);
    if (!url.pathname.startsWith(CONTROL_API_V2_PREFIX)) return nativeFetch(input, init);

    const path = url.pathname.slice(CONTROL_API_V2_PREFIX.length) || "/";
    const method = (init?.method ?? (input instanceof Request ? input.method : "GET")).toUpperCase();
    const body = await readBody(input, init);

    if (path === "/meta") {
      return json({
        product_version: "2.0.0",
        control_protocol_version: CONTROL_PROTOCOL_VERSION,
        schema_hash: CONTROL_SCHEMA_HASH,
        storage_layout: 1,
        backend_instance_id: "demo-instance",
      });
    }
    if (path === "/promotions") return json({ announcements: [], promotions: [] });
    if (path === "/about") return json(null);
    if (path === "/providers" && (method === "GET" || method === "POST")) {
      return json({
        revision: DEMO_REVISION,
        items: [
          {
            id: "demo-anthropic",
            sort_order: 1,
            name: "Anthropic",
            icon: "brand:anthropic",
            enabled: true,
            type: "anthropic",
            base_url: "https://api.anthropic.com",
            use_full_url: false,
            has_secret: true,
            openai_endpoint: "",
            openai_extra_params_enabled: false,
            openai_extra_params: {},
            custom_headers_enabled: false,
            custom_headers: {},
            anthropic_extra_params_enabled: false,
            anthropic_extra_params: {},
            discovered_models: ["claude-sonnet-4-20250514", "claude-opus-4-20250514"],
            discovered_at_ms: FIXED_NOW,
            models: models.slice(0, 2).map((m) => ({ ...m, provider_id: "demo-anthropic" })),
            created_at_ms: FIXED_NOW,
            updated_at_ms: FIXED_NOW,
          },
          {
            id: "demo-deepseek",
            sort_order: 2,
            name: "DeepSeek",
            icon: "brand:deepseek",
            enabled: true,
            type: "openai",
            base_url: "https://api.deepseek.com",
            use_full_url: false,
            has_secret: true,
            openai_endpoint: "/v1/chat/completions",
            openai_extra_params_enabled: false,
            openai_extra_params: {},
            custom_headers_enabled: false,
            custom_headers: {},
            anthropic_extra_params_enabled: false,
            anthropic_extra_params: {},
            discovered_models: ["deepseek-chat", "deepseek-reasoner"],
            discovered_at_ms: FIXED_NOW,
            models: models.slice(4, 6).map((m) => ({ ...m, provider_id: "demo-deepseek" })),
            created_at_ms: FIXED_NOW,
            updated_at_ms: FIXED_NOW,
          },
        ],
      });
    }
    if (path === "/providers/favicon") {
      return json({ icon: "brand:openai" });
    }
    if (/^\/providers\/[^/]+/.test(path)) {
      return method === "DELETE" ? empty() : json({ ...models[0], provider_id: "demo-anthropic" });
    }
    if (path === "/models" && (method === "GET" || method === "POST")) {
      return json({ revision: DEMO_REVISION, items: models });
    }
    if (path === "/models/order") return json({ revision: DEMO_REVISION, items: models });
    if (path === "/models/discover") return json({ models: models.map((model) => model.model_id) });
    if (/^\/models\/[^/]+\/tests\/[^/]+$/.test(path) && method === "POST") {
      return json({ duration_ms: 1_284, first_valid_response_ms: 418, output_tokens: 42, tokens_per_second: 38.6, tokens_estimated: false, output: "Mock connectivity test passed." });
    }
    if (/^\/models\/[^/]+\/tests\/[^/]+$/.test(path) || /^\/models\/[^/]+$/.test(path)) {
      return method === "DELETE" ? empty() : json(models[0]);
    }
    if (path === "/overview") return json(createOverview(url.searchParams));
    if (path === "/calls") return json({ items: calls, next_cursor: null });
    if (/^\/calls\/[^/]+$/.test(path)) {
      const id = decodeURIComponent(path.slice("/calls/".length));
      return json(calls.find((item) => item.call_id === id) ?? calls[0]);
    }
    if (/^\/calls\/[^/]+\/request$/.test(path)) {
      return json({
        headers: { authorization: "[REDACTED]", "content-type": "application/json" },
        body: { model: calls[0].model_id, stream: true, messages: [{ role: "user", content: "Mock Agent request" }] },
        byte_count: 8_426,
      });
    }
    if (/^\/calls\/[^/]+\/response$/.test(path)) {
      return json({
        chunks: [
          { seq: 1, received_offset_ms: 418, data: "event: response.created\n", byte_count: 128 },
          { seq: 2, received_offset_ms: 512, data: "event: response.output_text.delta\n", byte_count: 256 },
        ],
        total_chunks: 2,
        has_more: false,
      });
    }
    if (/^\/calls\/[^/]+\/trace$/.test(path)) return json(null);
    if (
      path === "/harness/cursor/status"
      || path === "/harness/cursor/ca/initialize"
      || path === "/harness/cursor/ca/reinstall"
      || path === "/harness/cursor/restart"
    ) return json(harnessStatus);
    if (path === "/harness/cursor/enabled") {
      const enabled = Boolean((body as { enabled?: unknown } | null)?.enabled);
      harnessStatus = {
        ...harnessStatus,
        integration: enabled ? "enabled" : "disabled",
        settings_applied: enabled,
        proxy_url: enabled ? "http://127.0.0.1:54321" : null,
      };
      return json(harnessStatus);
    }
    if (path === "/harness/cursor/auto-update") {
      const enabled = Boolean((body as { enabled?: unknown } | null)?.enabled);
      harnessStatus = {
        ...harnessStatus,
        auto_update_enabled: enabled,
        cursor_running: true,
      };
      return json(harnessStatus);
    }
    if (path === "/harness/cursor/selftest") return json(createSelfTest((body ?? {}) as CursorSelfTestInput));
    if (path === "/diagnostics") {
      return new Response(new Uint8Array([80, 75, 5, 6, ...Array<number>(18).fill(0)]), {
        headers: { "content-type": "application/zip", "content-disposition": 'attachment; filename="crbyok-demo-diagnostics.zip"' },
      });
    }
    if (path === "/harness/cursor/ca/user-trust") return json({ supported: false, argv_path: null, authority_configured: false, nss_available: false, nss_trusted: false, nss_note: null, system_trusted: false });
    if (path === "/harness/codex/status") return json(codexHarnessStatus);
    if (path === "/harness/codex/config" && body) {
      codexHarnessStatus = {
        ...codexHarnessStatus,
        config: { ...codexHarnessStatus.config, ...(body as CodexHarnessConfig) },
      };
      return json(codexHarnessStatus);
    }
    if (path === "/harness/codex/enabled") {
      const enabled = Boolean((body as { enabled?: unknown } | null)?.enabled);
      codexHarnessStatus = {
        ...codexHarnessStatus,
        enabled,
        has_token: enabled || codexHarnessStatus.has_token,
        config_state: enabled ? "applied" : "not_taken_over",
      };
      return json(codexHarnessStatus);
    }
    if (path === "/harness/codex/test") {
      return json({
        passed: true,
        model_id: codexHarnessStatus.resolved_model_public_id,
        http_status: 200,
        duration_ms: 215,
        message: "Codex 本地网关连通正常",
      });
    }
    if (path === "/harness/claude-code/status") return json(claudeCodeHarnessStatus);
    if (path === "/harness/claude-code/config" && body) {
      claudeCodeHarnessStatus = {
        ...claudeCodeHarnessStatus,
        config: { ...claudeCodeHarnessStatus.config, ...(body as ClaudeCodeHarnessConfig) },
      };
      return json(claudeCodeHarnessStatus);
    }
    if (path === "/harness/claude-code/enabled") {
      const enabled = Boolean((body as { enabled?: unknown } | null)?.enabled);
      claudeCodeHarnessStatus = {
        ...claudeCodeHarnessStatus,
        enabled,
        has_token: enabled || claudeCodeHarnessStatus.has_token,
        config_state: enabled ? "applied" : "not_taken_over",
      };
      return json(claudeCodeHarnessStatus);
    }
    if (path === "/harness/claude-code/test") {
      return json({
        passed: true,
        model_id: claudeCodeHarnessStatus.resolved_default_model_public_id,
        http_status: 200,
        duration_ms: 240,
        message: "Claude Code 本地网关连通正常",
      });
    }
    if (path === "/plugins") return json({ items: [] });
    if (path === "/plugins/browsers") return json({ items: [] });
    if (/^\/plugins\/[^/]+\/settings$/.test(path) && method === "PUT") return new Response(null, { status: 204 });
    if (/^\/plugins\/[^/]+\/open-url$/.test(path) && method === "POST") return new Response(null, { status: 204 });
    if (/^\/plugins\/[^/]+$/.test(path) && method === "GET") return json({ error: "not found" }, 404);
    if (path === "/plugins/registry") return json({ items: [], errors: [] });
    if (path === "/plugins/registry/install") return json({ pluginId: "demo", name: "Demo", version: "1.0.0", kind: "native", source: "custom" });
    if (path === "/plugins/registry/install/status") return json({ items: [] });
    if (/^\/plugins\/[^/]+\/resources\/[^/]+\/add\/[^/]+\/submit$/.test(path)) {
      return json({ added: 1, updated: 0, warnings: [], modelSyncError: null });
    }
    if (path.startsWith("/plugins/installed/") && method === "DELETE") return new Response(null, { status: 204 });
    if (path === "/plugins/runtime") return json({ state: "ready", version: "demo", target: null, phase: null, downloaded_bytes: 0, total_bytes: null, error: null });
    if (path === "/settings/plugin-registries") {
      if (method === "PUT" && body) return json(body);
      return json({
        customRegistryUrls: [],
        communityEnabled: true,
        communityRegistryUrl: "https://raw.githubusercontent.com/magpie-community/plugins/main/registry.json",
        updateCheckInterval: "6h",
      });
    }
    if (path === "/settings/run-mode") {
      if (method === "PUT") {
        const next = (body as { run_mode?: string } | null)?.run_mode;
        if (next === "standard" || next === "lite") {
          runMode = { ...runMode, run_mode: next, restart_required: next !== runMode.active_run_mode };
        }
      }
      return json(runMode);
    }
    if (path === "/settings/pricing") {
      if (method === "PUT") pricingSettings = body as typeof pricingSettings;
      return json(pricingSettings);
    }
    if (path === "/settings/default-headers") {
      if (method === "PUT") {
        const next = body as {
          enabled?: boolean;
          headers?: Record<string, string>;
          provider_scope?: typeof defaultHeadersSettings.provider_scope;
        } | null;
        defaultHeadersSettings = {
          enabled: Boolean(next?.enabled),
          headers: next?.headers ?? {},
          provider_scope: next?.provider_scope ?? "custom_only",
        };
      }
      return json(defaultHeadersSettings);
    }
    if (path === "/settings/redaction") {
      if (method === "PUT" && body && typeof body === "object") {
        demoRedactionSettings = body as typeof demoRedactionSettings;
      }
      return json(demoRedactionSettings);
    }
    if (path === "/settings/redaction/preview") {
      const payload = body as { text?: string } | null;
      const text = payload?.text ?? "";
      return json({
        masked_text: text.replace(/sk-[A-Za-z0-9_-]{12,}/g, "{{API_KEY_demo1234}}"),
        blocked: false,
        model_degraded: false,
        hits: [],
      });
    }
    if (path === "/settings/redaction/local-model") {
      if (method === "DELETE") {
        demoRedactionLocalModel = { ...demoRedactionLocalModel, state: "not_downloaded", downloaded_bytes: 0, loaded: false };
      }
      return json(demoRedactionLocalModel);
    }
    if (path === "/settings/redaction/local-model/download") {
      demoRedactionLocalModel = { ...demoRedactionLocalModel, state: "ready", downloaded_bytes: demoRedactionLocalModel.total_bytes };
      return json(demoRedactionLocalModel);
    }
    if (path === "/settings/default-headers/presets") {
      return json({
        presets: [
          {
            id: "claude_code",
            headers: {
              Accept: "application/json",
              "User-Agent": "claude-cli/2.1.330 (external, sdk-cli)",
              "X-Claude-Code-Session-Id": "{{session_id}}",
              "X-Stainless-Arch": "x64",
              "X-Stainless-Lang": "js",
              "X-Stainless-OS": "MacOS",
              "X-Stainless-Package-Version": "0.128.0",
              "X-Stainless-Retry-Count": "0",
              "X-Stainless-Runtime": "node",
              "X-Stainless-Runtime-Version": "v22.12.0",
              "X-Stainless-Timeout": "600",
              "anthropic-beta": "claude-code-20250219,interleaved-thinking-2025-05-14,context-management-2025-06-27,thinking-token-count-2026-05-13,advanced-tool-use-2025-11-20",
              "anthropic-dangerous-direct-browser-access": "true",
              "anthropic-version": "2023-06-01",
              "x-app": "cli",
            },
          },
          {
            id: "codex",
            headers: {
              accept: "text/event-stream",
              originator: "codex_exec",
              "session-id": "{{session_id}}",
              "thread-id": "{{thread_id}}",
              "user-agent": "codex_exec/0.166.0-alpha.5.1 (Mac OS 15.0; x86_64) dumb (codex_exec; 0.166.0-alpha.5.1)",
              "x-client-request-id": "{{request_id}}",
              "x-codex-beta-features": "remote_compaction_v2",
              "x-codex-turn-metadata": "{\"installation_id\":\"{{installation_id}}\",\"session_id\":\"{{session_id}}\",\"thread_id\":\"{{thread_id}}\",\"agent_name\":\"/root\",\"turn_id\":\"{{turn_id}}\",\"window_id\":\"{{session_id}}:0\",\"window_number\":0,\"context_window_id\":\"{{context_window_id}}\",\"request_kind\":\"turn\",\"history_initialization\":\"new\",\"root_turn_id\":\"{{turn_id}}\",\"thread_source\":\"user\",\"turn_trigger\":\"exec\",\"sandbox\":\"seatbelt\",\"sandbox_mode\":\"read-only\",\"auto_review_enabled\":false,\"node_repl_auto_review_required\":false,\"node_repl_disabled\":false,\"turn_started_at_unix_ms\":{{timestamp_ms}},\"analytics_enabled\":true,\"model\":\"{{model}}\"}",
              "x-codex-window-id": "{{session_id}}:0",
            },
          },
        ],
      });
    }
    if (path === "/settings/observability") {
      if (method === "PUT") detailed = Boolean((body as { detailed?: unknown } | null)?.detailed);
      return json({ detailed });
    }
    if (path === "/settings/ports") {
      if (method === "PUT") portSettings = body as typeof portSettings;
      return json(portSettings);
    }
    if (path === "/settings/external-api") {
      if (method === "PUT") {
        const next = body as ExternalApiSettingsInput;
        const action = next.credential?.action ?? "keep";
        const hasSecret = action === "replace"
          ? true
          : action === "clear"
            ? false
            : externalApiSettings.has_secret;
        externalApiSettings = { enabled: next.enabled, has_secret: hasSecret };
      }
      return json(externalApiSettings);
    }
    if (path === "/settings/proxy") {
      if (method === "PUT") {
        const next = body as ProxySettingsInput;
        const action = next.credential?.action ?? "keep";
        const hasSecret = action === "replace"
          ? true
          : action === "clear"
            ? false
            : proxySettings.has_secret;
        proxySettings = { mode: next.mode, address: next.address, auth_enabled: next.auth_enabled, username: next.username, has_secret: hasSecret };
      }
      return json(proxySettings);
    }
    if (path === "/settings/tab") {
      if (method === "PUT") tabSettings = body as TabSettings;
      return json(tabSettings);
    }
    if (path === "/settings/desktop") {
      if (method === "PUT") return json({ silent_start: Boolean((body as { silent_start?: boolean })?.silent_start), dock_icon_mode: "always" });
      return json({ silent_start: false, dock_icon_mode: "always" });
    }
    if (path === "/settings/cursor-errors") {
      if (method === "PUT") {
        const next = (body ?? {}) as {
          localize_enabled?: boolean;
          interface_locale?: "zh-CN" | "en-US" | "pt-BR";
        };
        if (typeof next.localize_enabled === "boolean") {
          demoCursorErrorSettings = { ...demoCursorErrorSettings, localize_enabled: next.localize_enabled };
        }
        if (next.interface_locale === "zh-CN" || next.interface_locale === "en-US" || next.interface_locale === "pt-BR") {
          demoCursorErrorSettings = { ...demoCursorErrorSettings, interface_locale: next.interface_locale };
        }
      }
      return json(demoCursorErrorSettings);
    }
    if (path === "/settings/commit") {
      return json({ model_id: "", prompt: "", prompt_locale: "zh-CN", default_prompt: "Generate a concise commit message." });
    }
    if (path === "/storage/quota") {
      if (method === "PUT") {
        const limit = (body as { limit_bytes?: number | null })?.limit_bytes ?? quota.suggested_limit_bytes;
        quota = { ...quota, configured_limit_bytes: limit, limit_bytes: limit };
      }
      return json(quota);
    }
    if (path === "/storage/report") {
      return json({
        file_bytes: 108 * 1024 * 1024,
        database_bytes: 107 * 1024 * 1024,
        wal_bytes: 1024 * 1024,
        shm_bytes: 0,
        page_size: 4096,
        page_count: 27_648,
        freelist_count: 1_024,
        auto_vacuum: 2,
      });
    }
    if (path === "/storage/tables") {
      return json({
        state: "ready",
        tables: [
          { name: "messages", bytes: 72 * 1024 * 1024 },
          { name: "checkpoint_messages", bytes: 18 * 1024 * 1024 },
          { name: "llm_calls", bytes: 9 * 1024 * 1024 },
        ],
      });
    }
    if (path === "/storage/statistics") {
      if (method === "DELETE") storage = { call_count: 0, trace_count: 0 };
      return json(storage);
    }
    if (path === "/storage/retention") return json(method === "PUT" ? body : { enabled: false, retention_days: 90 });
    if (path === "/storage/conversations") {
      return json({
        items: calls.slice(0, 6).map((call, index) => ({
          conversation_id: call.conversation_id,
          active_run_id: null,
          pinned: index === 0,
          message_count: 12 + index * 7,
          payload_bytes: (3 + index) * 1024 * 1024,
          run_count: index + 1,
          last_active_ms: call.created_at_ms,
        })),
      });
    }
    if (path === "/storage/jobs") {
      if (method === "POST") {
        const job: StorageJob = {
          job_id: `demo-job-${demoJobs.length + 1}`,
          kind: (body as { kind: StorageJob["kind"] }).kind,
          status: "succeeded",
          progress_percent: 100,
          summary: "completed in demo mode",
          result_json: null,
          error_message: null,
          created_at_ms: Date.now(),
          started_at_ms: Date.now(),
          finished_at_ms: Date.now(),
        };
        demoJobs.unshift(job);
        return json(job);
      }
      return json({ items: demoJobs });
    }
    if (path === "/storage/events") return json({ items: [] });
    if (path === "/storage/reset-runtime") return json({ scheduled: false });
    if (path === "/desktop/open-external-url") {
      const target = (body as { url?: string } | null)?.url;
      if (target) {
        const next = new URL(target, window.location.href);
        if (next.origin === window.location.origin && next.hash) window.location.hash = next.hash;
      }
      return empty();
    }
    if (path.endsWith("/dismissals")) return empty();

    return json({ error: { code: "not_found", message: `Unhandled demo endpoint: ${method} ${path}`, request_id: "demo" } }, 404);
  };
}

function createSelfTest(input: CursorSelfTestInput): CursorSelfTestReport {
  const enabled = harnessStatus.integration === "enabled";
  const paid = Boolean(input.model_id && input.paid_model_test);
  const checks: CursorSelfTestReport["checks"] = [
    { layer: "ca", status: "passed", code: "ca_ready", duration_ms: 1 },
    { layer: "takeover", status: enabled ? "passed" : "failed", code: enabled ? "takeover_ready" : "takeover_disabled", duration_ms: 1 },
    { layer: "backend_tcp", status: "passed", code: "backend_tcp_ok", duration_ms: 2 },
    { layer: "proxy_tcp", status: enabled ? "passed" : "failed", code: enabled ? "proxy_tcp_ok" : "proxy_unavailable", duration_ms: 2 },
    { layer: "proxy_https", status: enabled ? "passed" : "skipped", code: enabled ? "proxy_https_ok" : "proxy_unavailable", duration_ms: enabled ? 5 : 0 },
    { layer: "upstream", status: input.model_id ? "passed" : "skipped", code: input.model_id ? "upstream_reachable" : "model_not_selected", duration_ms: input.model_id ? 12 : 0 },
    { layer: "model_call", status: paid ? "passed" : "skipped", code: paid ? "model_call_ok" : "paid_test_not_requested", duration_ms: paid ? 48 : 0 },
  ];
  return { passed: checks.every((check) => check.status !== "failed"), full_cursor_roundtrip: false, ...(input.model_id ? { model_id: input.model_id } : {}), paid_model_test: paid, checks };
}

function createModel({ hash, order, name, type, url, modelId, endpoint = "/v1/responses" }: {
  hash: string;
  order: number;
  name: string;
  type: Model["type"];
  url: string;
  modelId: string;
  endpoint?: string;
}): Model {
  return {
    id: hash,
    sort_order: order,
    display_name: name,
    group_name: null,
    visible_clients: ["cursor", "codex", "claude_code"],
    type,
    base_url: url,
    use_full_url: false,
    has_secret: true,
    tooltip_data: `${name} Mock 通道`,
    model_id: modelId,
    reasoning_effort: type === "openai" ? "high" : null,
    openai_endpoint: type === "openai" ? endpoint : "",
    openai_extra_params_enabled: false,
    openai_extra_params: {},
    custom_headers_enabled: false,
    custom_headers: {},
    anthropic_extra_params_enabled: false,
    anthropic_extra_params: {},
    context_window_tokens: 200_000,
    max_completion_tokens: type === "openai" ? 32_000 : null,
    anthropic_max_tokens: type === "anthropic" ? 32_000 : null,
    anthropic_thinking_effort: type === "anthropic" ? "high" : null,
    thinking_budget_tokens: null,
    created_at_ms: FIXED_NOW - order * 86_400_000,
    updated_at_ms: FIXED_NOW,
  };
}

function createOverview(params: URLSearchParams): Overview {
  const start = Number(params.get("start_ms"));
  const end = Number(params.get("end_ms"));
  const duration = Number.isFinite(start) && Number.isFinite(end) && end > start ? end - start : 365 * 86_400_000;
  const granularity = duration <= 2 * 60 * 60_000 ? "minute" : duration <= 2 * 86_400_000 ? "hour" : "day";
  const step = granularity === "minute" ? 60_000 : granularity === "hour" ? 3_600_000 : 86_400_000;
  const count = granularity === "minute" ? Math.min(60, Math.max(10, Math.ceil(duration / step))) : granularity === "hour" ? Math.min(24, Math.max(8, Math.ceil(duration / step))) : Math.min(365, Math.max(7, Math.ceil(duration / step)));
  const series = createSeries(count, step, Number.isFinite(end) && end > 0 ? end : FIXED_NOW);
  const totals = series.reduce((sum, bucket) => ({
    input: sum.input + bucket.input_tokens,
    cacheRead: sum.cacheRead + bucket.cache_read_tokens,
    cacheWrite: sum.cacheWrite + bucket.cache_write_tokens,
    output: sum.output + bucket.output_tokens,
  }), { input: 0, cacheRead: 0, cacheWrite: 0, output: 0 });
  const llmCalls = Math.max(12, Math.round(count * 5.4));

  return {
    metrics: {
      llm_calls: llmCalls,
      successful_calls: llmCalls - Math.max(1, Math.floor(llmCalls * 0.008)),
      failed_calls: Math.max(1, Math.floor(llmCalls * 0.008)),
      token_usage: totals.input + totals.cacheRead + totals.cacheWrite + totals.output,
      prompt_tokens: totals.input + totals.cacheRead + totals.cacheWrite,
      input_tokens: totals.input,
      cache_read_tokens: totals.cacheRead,
      cache_write_tokens: totals.cacheWrite,
      output_tokens: totals.output,
    },
    token_usage_granularity: granularity,
    token_usage_series: series,
    observed_models: Array.from(
      calls
        .filter((call): call is CallSummary & { model_hash: string } => Boolean(call.model_hash))
        .reduce((map, call) => {
          const testCall = call.call_id.startsWith("model-test-");
          const existing = map.get(call.model_hash);
          if (!existing) {
            map.set(call.model_hash, {
              model_hash: call.model_hash,
              model_id: call.model_id,
              display_name: call.display_name,
              provider_type: call.provider_type,
              provider_url: call.provider_url,
              test_only: testCall,
            });
          } else if (existing.test_only && !testCall) {
            map.set(call.model_hash, { ...existing, test_only: false });
          }
          return map;
        }, new Map<string, { model_hash: string; model_id: string; display_name: string; provider_type: string; provider_url: string; test_only: boolean }>())
        .values(),
    ),
  };
}

function createSeries(count: number, step: number, end: number): OverviewTokenUsageBucket[] {
  return Array.from({ length: count }, (_, index) => {
    const wave = 0.72 + ((index * 17) % 31) / 50;
    return {
      bucket_start_ms: end - (count - index) * step,
      input_tokens: Math.round(800 * wave),
      cache_read_tokens: Math.round(79_200 * wave),
      cache_write_tokens: Math.round(7_500 * wave),
      output_tokens: Math.round(12_500 * wave),
    };
  });
}

async function readBody(input: RequestInfo | URL, init?: RequestInit): Promise<unknown> {
  const raw = init?.body ?? (input instanceof Request ? await input.clone().text() : null);
  if (typeof raw !== "string" || raw.length === 0) return null;
  try { return JSON.parse(raw) as unknown; }
  catch { return raw; }
}

function json(value: unknown, status = 200) {
  return new Response(JSON.stringify(value), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function empty() {
  return new Response(null, { status: 204 });
}
