import {groupCalls} from "../features/calls/grouping";
import {resolveCallClient} from "../features/calls/callSource";
import cursorCompatibility from "../../../../protocols/cursor/compatibility.json";
import {
  CONTROL_API_V2_PREFIX,
  CONTROL_PROTOCOL_VERSION,
  CONTROL_SCHEMA_HASH,
  type CallSummary,
  type DiagnosticsCapture,
  type ClaudeDesktopHarnessStatus,
  type RouteTrace,
  type RoutingGroup,
  type ClaudeCodeHarnessConfig,
  type ClaudeCodeHarnessStatus,
  type CodexHarnessConfig,
  type CodexHarnessStatus,
  type CursorHarnessStatus,
  type SetCursorOfficialModelsRequest,
  type CursorSelfTestInput,
  type CursorSelfTestReport,
  type ExternalApiSettings,
  type ExternalApiSettingsInput,
  type Model,
  type ImageGenerationSettings,
  type Overview,
  type OverviewTokenUsageBucket,
  type ProxySettings,
  type ProxySettingsInput,
  type QuotaStatus,
  type RemotePluginItem,
  type RunModeSettings,
  type StatisticsStorage,
  type StorageJob,
  type TabSettings,
  type SidebarClientsSettings,
} from "../api/generated";

const FIXED_NOW = Date.now() - 1_000;
const DEMO_REVISION = "demo-revision-v2";

const models: Model[] = [
  createModel({ hash: "mock-claude-sonnet", order: 1, name: "Claude Sonnet 4", type: "anthropic", url: "https://api.anthropic.com", modelId: "claude-sonnet-4-20250514" }),
  createModel({ hash: "mock-claude-opus", order: 2, name: "Claude Opus 4", type: "anthropic", url: "https://api.anthropic.com", modelId: "claude-opus-4-20250514" }),
  createModel({ hash: "mock-gpt", order: 3, name: "GPT-5.2", type: "openai", url: "https://api.openai.com", modelId: "gpt-5.2" }),
  createModel({ hash: "mock-o3", order: 4, name: "o3", type: "openai", url: "https://api.openai.com", modelId: "o3" }),
  createModel({ hash: "mock-deepseek-v3", order: 5, name: "DeepSeek V3.2", type: "openai", url: "https://api.deepseek.com", modelId: "deepseek-chat", endpoint: "/v1/chat/completions" }),
  createModel({ hash: "mock-deepseek-r1", order: 6, name: "DeepSeek R1", type: "openai", url: "https://api.deepseek.com", modelId: "deepseek-reasoner", endpoint: "/v1/chat/completions" }),
];

const routePlugin: import("../api/generated").PluginDescriptor = {
  id:"demo", name:"Demo", version:"1.0.0", kind:"native", source:"custom", enabled:true,
  canUninstall:false, icon:"", resources:[{type:"account",displayName:"Demo",actions:[],add:[],canRefresh:false,canRemove:false,
    resources:["A","B"].map(id=>({id,displayName:"Demo "+id,state:{status:"ready"},createdAtMs:0,updatedAtMs:0,metrics:[]}))}], providers:[{resourceType:"account",
    id:"chat", pluginId:"demo", providerType:"openai", displayName:"Demo", configured:true, hasModels:true,
    models:[{id:"plugin:demo/chat/gpt-5.2",pluginId:"demo",pluginName:"Demo",providerId:"chat",
      displayName:"GPT-5.2",modelId:"gpt-5.2",images:true,enabled:true,icon:"",providerType:"openai"}]
  }]
};

const codingGroup = {
  id: "route:coding", name: "Daily Coding", slug: "coding", revision: DEMO_REVISION,
  enabled: true, entries: ["cursor"], strategy: "ordered",
  members: [models[4].id, models[0].id, routePlugin.providers[0].models[0].id]
    .map(model_id => ({ model_id, enabled: true, destination: model_id })),
} satisfies RoutingGroup;

const codingTrace: RouteTrace = {
  group_id: codingGroup.id, group_name: codingGroup.name, slug: codingGroup.slug, revision: codingGroup.revision,
  request_id: "demo-coding", entry: "cursor", test: false, status: "completed",
  started_at_ms: FIXED_NOW - 540_812, duration_ms: 2_445,
  steps: [
    { call_id: "mock-call-005", model_id: models[4].id, label: "DeepSeek / DeepSeek V3.2", reason: "429", duration_ms: 812 },
    { call_id: "mock-call-004", model_id: models[0].id, label: "Anthropic / Claude Sonnet 4", reason: "completed", duration_ms: 1_633 },
  ],
};

const calls: CallSummary[] = Array.from({ length: 24 }, (_, index) => {
  const step = index === 4 ? codingTrace.steps[0] : index === 3 ? codingTrace.steps[1] : undefined;
  const model = step ? models.find(m => m.id === step.model_id)! : models[index % models.length];
  const failed = index === 4;
  return {
    call_kind: "provider_llm",
    route: "local_byok",
    routing: step ? codingTrace : null,
    call_id: step?.call_id ?? (index >= 12 ? "harness:codex:" : index % 3 === 1 ? "harness:claude-code:" : "") + `mock-call-${String(index + 1).padStart(3, "0")}`,
    run_id: step ? "mock-run-1" : `mock-run-${Math.floor(index / 3) + 1}`,
    conversation_id: step ? "mock-conversation-1" : `mock-conversation-${Math.floor(index / 4) + 1}`,
    cursor_http_version: step ? "HTTP/2" : index >= 12 || index % 3 === 1 ? null : index % 2 ? "HTTP/1.1" : "HTTP/2",
    provider_call_index: index + 1,
    model_hash: model.id,
    provider_type: model.type,
    provider_url: model.base_url,
    request_type: model.type === "anthropic" ? "messages" : model.openai_endpoint === "/v1/chat/completions" ? "chat_completions" : "responses",
    request_url: model.type === "anthropic" ? `${model.base_url}/v1/messages` : `${model.base_url}${model.openai_endpoint}`,
    model_id: model.model_id,
    display_name: model.display_name,
    reasoning_effort: index % 2 === 0 ? "high" : null,
    fast: index % 3 === 0,
    status: failed ? "error" : "completed",
    finish_reason: failed ? null : "stop",
    created_at_ms: failed ? codingTrace.started_at_ms : FIXED_NOW - index * 3 * 60_000,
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
    duration_ms: step?.duration_ms ?? 1_420 + index * 71,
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
    redaction: index === 0 ? {
      blocked: false, model_degraded: false, total_masked: 9, restored: 3, total_warned: 0, unresolved: 0,
      items: [
        { kind: "SECRET", finder: "rule", head: "", len: 40, count: 3, restored: 1, action: "mask", placeholder: "{{SECRET_a012}}" },
        { kind: "EMAIL", finder: "rule", head: "", len: 18, count: 2, restored: 1, action: "mask", placeholder: "{{EMAIL_b034}}" },
        { kind: "CUSTOM", finder: "custom", head: "", len: 11, count: 4, restored: 1, action: "mask", placeholder: "{{CUSTOM_c056}}" },
      ],
    } : null,
  };
});

const registry: RemotePluginItem[] = [
  {
    id: "command-code", name: "Command Code", providers: ["command-code-plan"],
    packageName: "@magpie-community/opencode-command-code-auth",
    summaryZh: "使用 Command Code 订阅中的模型。", summaryEn: "Use models from a Command Code subscription.",
  },
  {
    id: "kiro", name: "Kiro", providers: ["kiro"], packageName: "@magpie-community/opencode-kiro-auth",
    summaryZh: "通过 Kiro 账号或 API Key 连接模型。", summaryEn: "Connect with a Kiro account or API key.",
  },
].map((item) => ({ ...item, registryUrl: "https://example.invalid/registry.json", kind: "opencode", source: "community", status: "not_installed" }));

registry.push({
  id: "community.example-provider", name: "Example Provider", source: "community", kind: "opencode",
  version: "1.0.0", status: "not_installed", providers: [], packageName: "example-provider",
  registryUrl: "https://github.com/example/example-provider", downloadUrl: "github:example/example-provider",
  summaryZh: "示例供应商插件。", summaryEn: "Example provider plugin.",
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
  official_models: "show_all",
  http2_preferred: true,
  http1_fallback: false,
  last_agent_http_version: null,
  agent_busy: false,
  molten_relay_enabled: false,
  molten_relay_configured: true,
  molten_relay_state: "disabled",
  proxy_url: "http://127.0.0.1:54321",
  ca_install_command: null,
  public_tab_outage_count: 0,
  account_mode: "real",
  account_email: "dev@example.com",
  has_real_account_backup: false,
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
let detailed = true;
let portSettings = { proxy_port: 0, service_port: 0 };
const groupHistory=new Map<string,import("../api/generated").RoutingGroup[]>();
const reservedGroupSlugs = new Set<string>();
let routeGroups: RoutingGroup[] = [
  codingGroup,
  {
    id: "route:review", name: "Code Review", slug: "review", revision: DEMO_REVISION,
    enabled: true, entries: ["cursor", "codex"], strategy: "rotate",
    members: [models[2].id, routePlugin.providers[0].models[0].id]
      .map(model_id => ({ model_id, enabled: true, destination: model_id })),
  },
];
let externalApiSettings: ExternalApiSettings = { enabled: false, has_secret: false, max_body_size_mib: 64 };
let proxySettings: ProxySettings = { mode: "default", address: "", auth_enabled: false, username: "", has_secret: false };
let modelDisplay={revision:"",items:[] as import("../api/generated").ModelDisplayItem[]};
const sidebar: SidebarClientsSettings = {
  pending: false,
  items: [{client: "cursor", visible: true}, {client: "codex", visible: true}, {client: "claude_code", visible: true},{client:"claude_desktop",visible:false}],
};
let imageSettings: ImageGenerationSettings = { mode: "off" };
const demoImage = createModel({ hash: "mock-image", order: 7, name: "Demo Image", type: "openai", url: "https://api.openai.com", modelId: "demo-image" });
const demoProviders=[
          { id: "demo-anthropic", name: "Anthropic", entries: models.slice(0, 2) },
          { id: "demo-openai", name: "OpenAI", entries: [...models.slice(2, 4), { ...demoImage, image_generation: true }] },
          { id: "demo-deepseek", name: "DeepSeek", entries: models.slice(4, 6) },
        ].map(({ id, name, entries }, index) => ({
          id, name, sort_order: index + 1, icon: "brand:" + name.toLowerCase(), enabled: true,
          type: entries[0].type, base_url: entries[0].base_url, has_secret: true, use_full_url: false,
          openai_endpoint: entries[0].openai_endpoint ?? "",
          openai_extra_params_enabled: false, openai_extra_params: {},
          custom_headers_enabled: false, custom_headers: {},
          anthropic_extra_params_enabled: false, anthropic_extra_params: {},
          discovered_models: [...entries.map((model) => model.model_id),name.toLowerCase()+"-preview"],
          discovered_at_ms: FIXED_NOW,
          models: entries.map((model) => ({ ...model, provider_id: id })),
          created_at_ms: FIXED_NOW, updated_at_ms: FIXED_NOW,
        }));
let tabSettings: TabSettings = { mode: "direct", address: "" };
let defaultHeadersSettings = {
  enabled: false,
  headers: {} as Record<string, string>,
  provider_scope: "custom_only" as "custom_only" | "plugin_only" | "all" | "none",
};
let demoRedactionSettings = {
  enabled: true,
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
let demoReviewSettings = {
  agent_review_mode: "official" as "official" | "byok",
  agent_review_model_id: "",
  agent_review_budget: "standard" as "compact" | "standard" | "deep",
  agent_review_prompt: "",
  auto_review_mode: "official" as "official" | "byok" | "manual",
  auto_review_model_id: "",
  auto_review_timeout_secs: 15,
  auto_review_retry_once: true,
  auto_review_fallback_enabled: false,
  auto_review_fallback_model_id: "",
};
let storage: StatisticsStorage = {
  call_count: calls.length,
  trace_count: calls.length,
  detailed_call_count: calls.length,
  detail_bytes: 18 * 1024 * 1024,
  trace_artifact_bytes: 4 * 1024 * 1024,
};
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
  local_models_bytes: 38_958_270,
  plugins_bytes: 18 * 1024 * 1024,
  logs_bytes: 6 * 1024 * 1024,
  config_bytes: 2 * 1024 * 1024,
  reclaimable_bytes: 32 * 1024 * 1024,
};
const demoJobs: StorageJob[] = [];

export function installDemoApi() {
  const nativeFetch = window.fetch.bind(window);
  let capture: DiagnosticsCapture = {state:"recent", duration_ms:0, event_count:0, catalog_responses:0, inference_requests:0, local_routes:0, model_attempts:0, official_routes:0, findings:["no_traffic"]};
  let started = 0;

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
        history_state: "ready",
      });
    }
    if (path === "/promotions") return json({ announcements: [], promotions: [] });
    if (path === "/about") return json(null);
    if (path === "/remote/web/status") {
      return json({ enabled: false, origin: null, login: "", gateway_online: false,
        cursor_connected: false, ready: false, workspaces: [], browser_requests: [], browser_grants: [], connections: [], binding: null, first_computer: false, revocation_pending: false });
    }
    if (path === "/remote/status") {
      return json({
        enabled: true,
        running: true,
        clients: [
          { id: "cursor", supported: true, enabled: true, connected: true },
          { id: "codex", supported: false, enabled: false, connected: false },
          { id: "claude_code", supported: false, enabled: false, connected: false },
        ],
        device_id: "demo000000000000000000000000000000000000000000000000000000000000",
        fingerprint: "DEMO 1234 5678 90AB CDEF 1234 5678 90AB",
        relays: [],
        direct_addrs: [],
        active_qr: null,
        pending_pairing: null,
        devices: [{
          device_id: "demo-phone", platform: "ios", name: "Demo iPhone", online: true, away: false,
          paired_at_ms: FIXED_NOW - 86_400_000, last_seen_ms: FIXED_NOW, path_kind: "lan_direct", rtt_ms: 8,
        }],
        audit_log: [],
        error: null,
      });
    }
    if (path === "/remote/settings") {
      return json({
        enabled: true,
        lan_discovery: true,
        device_name: "Demo Desktop",
        relay_mode: "auto",
        custom_relay_url: "",
        direct_udp_port: 47200,
        public_address: "",
        exposed_clients: ["cursor"],
      });
    }
    if (path === "/remote/notify") {
      return json({
        enabled: false,
        provider: "none",
        endpoint_url: "",
        notify_needs_input: true,
        notify_turn_done: true,
        has_secret: false,
      });
    }
    if (path.startsWith("/remote/")) return empty();
    if (path.startsWith("/routing-groups")) {
      const id = decodeURIComponent(path.split("/")[2] ?? "");
      const existing=routeGroups.find(g=>g.id===id);
      if (path.endsWith("/preview")||path.endsWith("/health")) {
        const group=existing??(body as import("../api/generated").RoutePreviewInput).group;
        const input=body as import("../api/generated").RoutePreviewInput|undefined;
        const rule=group.strategy!=="manual"&&group.policy?.rules?.find(r=>!r.images&&!r.effort&&!r.min_input&&!r.max_input&&(!r.entry||r.entry===(input?.entry??group.entries[0])));
        const sorted=[...group.members];
        if(rule)sorted.sort((a,b)=>Number(rule.targets?.includes(b.model_id))-Number(rule.targets?.includes(a.model_id)));
        let rank=0;
        return json({ recent: id === codingGroup.id ? [codingTrace] : [],versions:groupHistory.get(id)??[],rows: sorted.map(m => {
          const model = models.find(x => x.id === m.model_id);
          const plugin = routePlugin.providers[0].models.find(x=>x.id===m.model_id);
          const reason = !m.enabled ? "disabled" : !model && !plugin ? "unavailable" :
            group.strategy==="manual" && m.model_id!==group.manual_target ? "manual" : "ready";
          return { ...m, label: model?.display_name ?? plugin?.displayName ?? m.model_id,
            host: model?.base_url ?? (plugin ? "plugin://demo/chat" : ""), protocol: model?.type ?? "plugin",
            accounts_ready:plugin?m.options?.accounts?.length||2:null,accounts_total:plugin?m.options?.accounts?.length||2:null,
            destination: m.model_id, rank:reason==="ready"? ++rank : null,
            context: model?.context_window_tokens??0, cooldown_seconds:0, reason };
        }) });
      }

      if (path.endsWith("/reset")) return empty();
      if (path.endsWith("/test")) return json({ status: "completed", steps: [] });
      if (method === "GET") return json(id ? routeGroups.find(g => g.id === id) : { items: routeGroups, reserved_slugs: [...reservedGroupSlugs] });
      if(existing)groupHistory.set(id,[existing,...(groupHistory.get(id)??[])]);
      routeGroups = routeGroups.filter(g => g.id !== id);
      if (method === "DELETE" && existing) reservedGroupSlugs.add(existing.slug);
      if (method === "DELETE") return empty();
      const item = { ...body as import("../api/generated").RoutingGroup, id: id || "route:" + crypto.randomUUID(), revision: DEMO_REVISION };
      routeGroups.push(item);
      return json(item);
    }
    if(path==="/providers"){
      if(method==="POST"){
        const input=body as import("../api/generated").ProviderInput;
        const id="demo-"+crypto.randomUUID();
        const entries=(input.models??[]).map((m,i)=>({...createModel({hash:id+"-"+i,order:i,name:m.display_name||m.model_id,type:input.type,url:input.base_url,modelId:m.model_id}),provider_id:id}));
        const p={...demoProviders[0],id,name:input.name,icon:"",base_url:input.base_url,enabled:input.enabled??true,type:input.type,discovered_models:input.discovered_models??[],models:entries};
        models.push(...entries);demoProviders.push(p);
      }
      return json({revision:DEMO_REVISION,items:demoProviders});
    }
    const target=demoProviders.find(p=>p.id===decodeURIComponent(path.split("/")[2]??""));
    if(target&&path==="/providers/"+target.id+"/models"&&method==="PUT"){
      const incoming=body as import("../api/generated").SyncProviderModelsRequest;
      const next=incoming.models.map((m,i)=>{
        const prior=target.models.find(x=>x.model_id===m.model_id);
        if(prior)return prior;
        const added={...createModel({hash:crypto.randomUUID(),order:i,name:m.display_name||m.model_id,type:target.type,url:target.base_url,modelId:m.model_id}),provider_id:target.id};
        models.push(added);return added;
      });
      target.models=next;return json(target);
    }
    if(target&&path==="/providers/"+target.id){
      if(method==="DELETE"){demoProviders.splice(demoProviders.indexOf(target),1);return empty()}
      if(method==="PUT"){
        const input=body as import("../api/generated").ProviderInput;
        Object.assign(target,{name:input.name,enabled:input.enabled,base_url:input.base_url,enabled_clients:input.enabled_clients})
      }
      return json(target)
    }
    if (path.endsWith("/reachability")) return json({http_status:200, duration_ms:42, timed_out:false});
    if (path === "/providers/favicon") {
      return json({ icon: "brand:openai" });
    }
    const modelUpdate = path.match(/^\/providers\/([^/]+)\/models\/([^/]+)$/);
    if (modelUpdate && method === "PUT") {
      const model = target?.models.find((m) => m.id === decodeURIComponent(modelUpdate[2]));
      if (!model) return new Response(null, {status:404});
      Object.assign(model, body);
      const source=models.find(m=>m.id===model.id);if(source)Object.assign(source,body);
      return json({...model,provider_id:modelUpdate[1]});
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
    if (path === "/calls") {
      const params = url.searchParams;
      const start = Number(params.get("cursor"));
      const limit = Math.min(80, Number(params.get("limit")) || 12);
      const filtered = calls.filter((item) =>
        (!params.get("client") || resolveCallClient(item).kind === params.get("client")) &&
        (!params.get("status") || item.status === params.get("status")) &&
        (!params.get("model_hash") || item.model_hash === params.get("model_hash")) &&
        item.created_at_ms >= Number(params.get("from_ms")) &&
        (!params.get("to_ms") || item.created_at_ms < Number(params.get("to_ms"))));
      const groups = groupCalls(filtered, params.get("group_by") ?? "attempt");
      return json({ items: groups.slice(start, start + limit).flat(), next_cursor: start + limit < groups.length ? String(start + limit) : null });
    }
    if (/^\/calls\/[^/]+$/.test(path)) {
      const id = decodeURIComponent(path.slice("/calls/".length));
      return json(calls.find((item) => item.call_id === id) ?? calls[0]);
    }
    if (/^\/calls\/[^/]+\/request$/.test(path)) {
      const call = calls.find(item => item.call_id === decodeURIComponent(path.split("/")[2]));
      return json({
        headers: { authorization: "[REDACTED]", "content-type": "application/json" },
        body: { model: call?.model_id, stream: true, messages: [{ role: "user", content: "Mock Agent request" }] },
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
    ) return json(harnessStatus);
    if (path === "/harness/cursor/restart") {
      const proxy = (body as { use_local_proxy?: unknown } | null)?.use_local_proxy;
      if (typeof proxy !== "boolean" || (proxy && (harnessStatus.platform !== "windows" || harnessStatus.integration !== "enabled"))) {
        return json({ message: "Invalid Cursor launch mode" }, 400);
      }
      harnessStatus = { ...harnessStatus, cursor_running: true, proxy_restart_required: false };
      return json(harnessStatus);
    }
    if (path === "/harness/cursor/account/switch") {
      const mode = (body as { mode?: unknown } | null)?.mode;
      if (mode === "virtual") {
        harnessStatus = {
          ...harnessStatus,
          account_mode: "virtual",
          account_email: "cursor@ai.com",
          has_real_account_backup: true,
        };
        return json(harnessStatus);
      }
      if (mode === "real") {
        harnessStatus = {
          ...harnessStatus,
          account_mode: harnessStatus.has_real_account_backup ? "real" : "signed_out",
          account_email: harnessStatus.has_real_account_backup ? "dev@example.com" : null,
          has_real_account_backup: false,
        };
        return json(harnessStatus);
      }
      return json({ message: "Invalid Cursor account mode" }, 400);
    }
    if (path === "/harness/cursor/enabled") {
      const enabled = Boolean((body as { enabled?: unknown } | null)?.enabled);
      harnessStatus = {
        ...harnessStatus,
        integration: enabled ? "enabled" : "disabled",
        settings_applied: enabled,
        molten_relay_state: harnessStatus.molten_relay_enabled
          ? (enabled ? "applied" : "pending_takeover")
          : "disabled",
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
    if (path === "/harness/cursor/official-models") {
      const { mode } = body as SetCursorOfficialModelsRequest;
      harnessStatus = { ...harnessStatus, official_models: mode };
      return json(harnessStatus);
    }
    if (path === "/harness/cursor/http2") {
      const enabled = Boolean((body as { enabled?: unknown } | null)?.enabled);
      harnessStatus = { ...harnessStatus, http2_preferred: enabled, last_agent_http_version: null };
      return json(harnessStatus);
    }
    if (path === "/harness/cursor/molten-relay") {
      const enabled = Boolean((body as { enabled?: unknown } | null)?.enabled);
      harnessStatus = {
        ...harnessStatus,
        molten_relay_enabled: enabled,
        molten_relay_configured: true,
        molten_relay_state: enabled
          ? (harnessStatus.settings_applied ? "applied" : "pending_takeover")
          : "disabled",
        cursor_running: true,
      };
      return json(harnessStatus);
    }
    if (path === "/harness/cursor-cli/status") {
      return json({
        enabled: false,
        installed: true,
        binary_path: "/usr/local/bin/cursor-agent",
        config_state: "not_taken_over",
        proxy_ready: Boolean(harnessStatus.proxy_url),
        profile_paths: ["~/.zshrc"],
        env_file_path: "~/Library/Application Support/dev.crbyok.desktop/cursor-agent-proxy.env",
      });
    }
    if (path === "/harness/cursor-cli/enabled") {
      const enabled = Boolean((body as { enabled?: unknown } | null)?.enabled);
      return json({
        enabled,
        installed: true,
        binary_path: "/usr/local/bin/cursor-agent",
        config_state: enabled ? "applied" : "not_taken_over",
        proxy_ready: Boolean(harnessStatus.proxy_url),
        profile_paths: ["~/.zshrc"],
        env_file_path: "~/Library/Application Support/dev.crbyok.desktop/cursor-agent-proxy.env",
      });
    }
    if (path === "/harness/grok-cli/status") {
      return json({
        enabled: false,
        installed: true,
        binary_path: "/usr/local/bin/grok",
        config_state: "not_taken_over",
        config_path: "~/.grok/config.toml",
        base_url: "http://127.0.0.1:8787/harness/grok/v1",
        synced_models: 0,
        has_token: false,
      });
    }
    if (path === "/harness/grok-cli/enabled") {
      const enabled = Boolean((body as { enabled?: unknown } | null)?.enabled);
      return json({
        enabled,
        installed: true,
        binary_path: "/usr/local/bin/grok",
        config_state: enabled ? "applied" : "not_taken_over",
        config_path: "~/.grok/config.toml",
        base_url: "http://127.0.0.1:8787/harness/grok/v1",
        synced_models: enabled ? 2 : 0,
        has_token: enabled,
      });
    }
    if (path === "/harness/cursor/selftest") return json(createSelfTest((body ?? {}) as CursorSelfTestInput));
    if (path === "/desktop/open-logs-dir") return empty();
    if (path === "/diagnostics/capture") {
      const action = (body as {action?:string} | undefined)?.action;
      if (action === "start") {
        started = Date.now();
        capture = { ...capture, state: "recording" };
      }
      if (capture.state === "recording") {
        capture.duration_ms = Math.min(Date.now() - started, 600_000);
        if (action === "stop" || capture.duration_ms === 600_000) capture.state = "finished";
      }
      if (action === "discard") capture = { ...capture, state:"recent", duration_ms:0 };
      return json(capture);
    }
    if (path === "/diagnostics/preview") {
      return json({
        capture, preview_id: "demo", destination_host: "demo.invalid", expires_in_seconds: 600,
        files: [{ name: "summary.json", bytes: 1024 }, { name: "logs/redacted.log", bytes: 4096 }],
        zip_bytes: 1250, source_log_count: 3, event_count: 21, included_count: 0, omitted_count: 0,
        sanitized_note: (body as { note?: string })?.note ?? "", warnings: [],
      });
    }
    if (path === "/diagnostics/upload") return json({ report_id: "D7F3K2QX", zip_bytes: 1250, file_count: 2 });
    if (path === "/diagnostics/cancel") return json({ state: "discarded" });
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
    if (path === "/harness/claude-desktop/status") return json({
      installed: true, enabled: false, config_state: "not_taken_over", has_token: false, restart_required: false,
      config_path: "~/Library/Application Support/Claude/claude_desktop_config.json",
      profile_path: "~/Library/Application Support/Claude",
      base_url: "http://127.0.0.1:52690/harness/claude-desktop",
      runtimes: [{ kind: "desktop", label: "Claude Desktop", installed: true, version: "19.56994.1" }],
      config: { default_model_id: models[0].id, opus_model_id: models[1].id },
    } satisfies ClaudeDesktopHarnessStatus);
    if (path === "/harness/claude-desktop/localization/status") return json({
      installed: true, supported: true, state: "applied", app_version: "19.56994.1",
      applied_app_version: "19.56994.1", applied_language: "zh-CN", applied_patch_version: "1.4.39",
      has_backup: true, source_repo: "javaht/claude-desktop-zh-cn",
    });
    if (path === "/harness/claude-desktop/localization/check-update") return json({
      current_version: "1.4.39", latest_version: "1.4.39", update_available: false,
    });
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
    if (path === "/plugins") return json({ items: [routePlugin] });
    if (path === "/plugins/demo") return json(routePlugin);
    if (path === "/plugins/demo/providers/chat/models/enabled" && method === "PUT") {
      const update = body as import("../api/generated").PluginModelEnabledRequest;
      const model = routePlugin.providers[0].models.find(m=>m.modelId===update.modelId);
      if (!model) return new Response(null,{status:404});
      model.enabled = update.enabled;
      if(update.visibleClients)model.visibleClients=update.visibleClients;
      model.displayName = update.displayName || model.displayName;
      model.imageGeneration = update.imageGeneration ?? model.imageGeneration;
      return empty();
    }
    if (path === "/plugins/demo/settings" && method === "PUT") {
      Object.assign(routePlugin,body);
      return empty();
    }
    if (path === "/plugins/browsers") return json({ items: [] });
    if (/^\/plugins\/[^/]+\/settings$/.test(path) && method === "PUT") return new Response(null, { status: 204 });
    if (/^\/plugins\/[^/]+\/open-url$/.test(path) && method === "POST") return new Response(null, { status: 204 });
    if (path === "/plugins/registry") return json({ items: registry, errors: [] });
    if (path === "/plugins/registry/install") return json({ pluginId: "demo", name: "Demo", version: "1.0.0", kind: "native", source: "custom" });
    if (path === "/plugins/registry/install/status") return json({ items: [] });
    if (/^\/plugins\/[^/]+\/resources\/[^/]+\/add\/[^/]+\/submit$/.test(path)) {
      return json({ added: 1, updated: 0, warnings: [], modelSyncError: null });
    }
    if (path.startsWith("/plugins/installed/") && method === "DELETE") return new Response(null, { status: 204 });
    if (path === "/plugins/runtime") return json({ state: "ready", version: "demo", target: null, phase: null, downloaded_bytes: 0, total_bytes: null, error: null });
    if (/^\/plugins\/[^/]+$/.test(path) && method === "GET") return json({ error: "not found" }, 404);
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
        externalApiSettings = { enabled: next.enabled, has_secret: hasSecret, max_body_size_mib: next.max_body_size_mib };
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
    if(path==="/settings/model-display"){
      if(method==="PUT")modelDisplay={...(body as typeof modelDisplay),revision:crypto.randomUUID()};
      return json(modelDisplay);
    }
    if (path === "/settings/sidebar-clients") {
      if (method === "PUT") sidebar.items = (body as SidebarClientsSettings).items;
      return json(sidebar);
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
    if (path === "/settings/image-generation") {
      if (method === "PUT" && body) imageSettings = body as ImageGenerationSettings;
      return json({ settings: imageSettings, models: [demoImage], plugin_models: [] });
    }
    if (path === "/settings/image-generation/test" && method === "POST") {
      return json({ preview: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=", elapsed_ms: 24 });
    }
    if (path === "/settings/commit") {
      return json({ model_id: "", prompt: "", prompt_locale: "zh-CN", default_prompt: "Generate a concise commit message." });
    }
    if (path === "/settings/review") {
      if (method === "PUT" && body) {
        demoReviewSettings = { ...demoReviewSettings, ...(body as Partial<typeof demoReviewSettings>) };
      }
      return json({
        ...demoReviewSettings,
        default_agent_review_prompt: "Review the diff for concrete bugs and security regressions.",
      });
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
      if (method === "DELETE") {
        const scope = (body as { scope?: string } | null)?.scope;
        storage = scope === "all"
          ? { call_count: 0, trace_count: 0, detailed_call_count: 0, detail_bytes: 0, trace_artifact_bytes: 0 }
          : { ...storage, detailed_call_count: 0, detail_bytes: 0, trace_artifact_bytes: 0 };
      }
      return json(storage);
    }
    if (path === "/storage/retention") return json(method === "PUT" ? body : { enabled: false, retention_days: 90 });
    if (path === "/storage/conversations") {
      const sort = url.searchParams.get("sort");
      const filter = url.searchParams.get("filter") ?? "all";
      const q = (url.searchParams.get("q") ?? "").trim().toLowerCase();
      const limit = Number(url.searchParams.get("limit") ?? 100);
      const offset = Number(url.searchParams.get("offset") ?? 0);
      const previews = localStorage.getItem("crbyok.locale") === "en-US" ? [
        "Review storage quotas and disk usage",
        "Debug an SSH proxy timeout",
        "Tune SQLite WAL checkpoints",
        "Check translations and bundle size",
        "Restore placeholders in streamed replies",
        "Compare tool calls in the Responses API",
      ] : [
        "重构存储配额计算与全局资产面板",
        "排查 Beta Agents Window SSH 代理超时",
        "优化 Rust SQLite WAL 检查点策略",
        "添加多语言翻译与打包体积预算检查",
        "修复流式响应内容还原边界条件",
        "对比 OpenAI Responses API 工具调用格式",
      ];
      const workspaces = ["cursor-byok", "cursor-byok", "api-gateway", "desktop-ui", "cursor-byok", "sdk-core"];
      const all = calls.slice(0, 6).map((call, index) => ({
        conversation_id: call.conversation_id,
        active_run_id: null,
        pinned: index === 0,
        message_count: 12 + index * 10,
        payload_bytes: (3 + index) * 1024 * 1024,
        attachment_bytes: index % 2 === 0 ? (index + 1) * 2 * 1024 * 1024 : 0,
        run_count: index + 1,
        last_active_ms: call.created_at_ms,
        preview: previews[index % previews.length],
        workspace_name: workspaces[index % workspaces.length],
      }));
      const total_bytes = all.reduce((sum, item) => sum + item.payload_bytes, 0);
      const total_attachment_bytes = all.reduce((sum, item) => sum + item.attachment_bytes, 0);
      let filtered = all.filter((item) => {
        if (filter === "pinned") return item.pinned;
        if (filter === "unpinned") return !item.pinned;
        if (filter === "stale30d") return item.last_active_ms < Date.now() - 30 * 86_400_000;
        return true;
      });
      if (q) {
        filtered = filtered.filter((item) =>
          item.conversation_id.toLowerCase().includes(q)
          || item.preview.toLowerCase().includes(q)
          || item.workspace_name.toLowerCase().includes(q),
        );
      }
      if (sort === "size_desc") {
        filtered.sort((a, b) => (b.payload_bytes + b.attachment_bytes) - (a.payload_bytes + a.attachment_bytes));
      } else {
        filtered.sort((a, b) => Number(b.pinned) - Number(a.pinned) || b.last_active_ms - a.last_active_ms);
      }
      const items = filtered.slice(offset, offset + limit);
      return json({
        items,
        total_count: all.length,
        filtered_count: filtered.length,
        total_bytes,
        total_attachment_bytes,
        has_more: offset + limit < filtered.length,
      });
    }
    if (/^\/storage\/conversations\/[^/]+\/preview$/.test(path)) {
      const id = decodeURIComponent(path.slice("/storage/conversations/".length, -"/preview".length));
      return json({
        conversation_id: id,
        active_run_id: null,
        pinned: false,
        message_count: 24,
        payload_bytes: 5 * 1024 * 1024,
        attachment_bytes: 2 * 1024 * 1024,
        run_count: 3,
        last_active_ms: FIXED_NOW,
        workspace_name: "cursor-byok",
        workspace_path: "/Users/demo/cursor-byok",
        total_checkpoint_messages: 24,
        messages: [
          { role: "user", text: "重构存储配额计算与全局资产面板", tool_call_count: 0, image_count: 1, image_bytes: 2 * 1024 * 1024, truncated_text: false },
          { role: "assistant", text: "已完成全局存储配额拆分，并新增调用详细负载 7 天自动过期与对话预览。", tool_call_count: 4, image_count: 0, image_bytes: 0, truncated_text: false },
        ],
      });
    }
    if (path === "/storage/logs/clear" && method === "POST") {
      const removed_bytes = quota.logs_bytes ?? 0;
      quota = { ...quota, logs_bytes: 0 };
      return json({ removed_files: removed_bytes > 0 ? 3 : 0, removed_bytes });
    }
    if (path === "/desktop/open-data-dir" && method === "POST") return empty();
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
    visible_clients: ["cursor", "codex", "claude_code", "claude_desktop"],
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
    preset_context: null,
    preset_effort: null,
    preset_fast: null,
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
    cursor_messages: params.get("client_activity") === "true"
      ? new Set(calls.filter(c=>c.created_at_ms>=start && c.created_at_ms<end && !c.call_id.includes(":") && !c.routing?.test).map(c=>c.run_id)).size
      : undefined,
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
    const date = new Date(end - (count - index) * step);
    const day = Math.floor(date.getTime() / 86_400_000);
    const activity = step < 86_400_000 ? index : day;
    const weekend = date.getUTCDay() === 0 || date.getUTCDay() === 6;
    const wave = (weekend ? 0.28 : 0.95) * (1 + 0.36 * Math.cos(activity * 1.2) + 0.23 * Math.sin(activity * 0.37));
    return {
      bucket_start_ms: end - (count - index) * step,
      input_tokens: Math.round(9_800 * wave),
      cache_read_tokens: Math.round(61_200 * wave),
      cache_write_tokens: Math.round(11_500 * wave),
      output_tokens: Math.round(20_500 * wave),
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
