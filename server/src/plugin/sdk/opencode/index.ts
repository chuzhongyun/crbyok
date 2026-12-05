import type { ProviderPluginDefinition } from "../plugin.ts";
import type { ProviderSupport } from "../provider.ts";
import type { ResourceAddMethod, ResourceSupport } from "../resource.ts";
import { buildApiFormMethod, buildImportSupport, buildOAuthMethod } from "./auth_methods.ts";
import { buildProviderSupport } from "./invoke.ts";
import {
  asRecord,
  createShellShim,
  type OpenCodeHooks,
  readPackageMetadata,
  sanitizeId,
} from "./types.ts";
import { buildCheckinAction, buildRefreshHandler, presentOpenCodeResource } from "./usage.ts";

export async function loadOpenCodePlugin(
  entryUrl: string,
  dataDir: string,
): Promise<ProviderPluginDefinition> {
  const mod = await import(entryUrl) as Record<string, unknown>;
  const authUpdateListeners = new Map<string, (body: Record<string, unknown>) => void>();
  const pkgMeta = readPackageMetadata(dataDir);
  const defaultOptions = pkgMeta.options;

  const input = {
    directory: dataDir,
    worktree: dataDir,
    project: { id: "crbyok", worktree: dataDir },
    $: createShellShim(dataDir),
    magpie: {
      version: "crbyok-compat",
      option: (key: string) => defaultOptions[key],
      log: () => {},
    },
    client: {
      auth: {
        set: async (args: { path?: { id?: string }; body?: Record<string, unknown> }) => {
          const id = args?.path?.id;
          if (id && args.body) {
            authUpdateListeners.get(id)?.(args.body);
          }
          return { data: true };
        },
      },
      tui: { showToast: async () => ({ data: true }) },
      app: { log: async () => ({ data: true }) },
      config: { get: async () => ({ data: {} }) },
    },
  };

  const candidates: Array<[string, (input: unknown) => Promise<unknown> | unknown]> = [];
  for (const [exportName, exported] of Object.entries(mod)) {
    if (exportName.startsWith("_")) continue;
    if (typeof exported === "function") {
      candidates.push([exportName, exported as (input: unknown) => Promise<unknown> | unknown]);
    } else if (exportName === "default" && asRecord(exported)) {
      for (const [subName, subVal] of Object.entries(asRecord(exported)!)) {
        if (!subName.startsWith("_") && typeof subVal === "function") {
          candidates.push([subName, subVal as (input: unknown) => Promise<unknown> | unknown]);
        }
      }
    }
  }

  const providers: ProviderSupport[] = [];
  const resources: ResourceSupport[] = [];
  const seenProviderIds = new Set<string>();

  for (const [exportName, fn] of candidates) {
    let hooks: OpenCodeHooks | null = null;
    try {
      const candidate = await fn(input);
      hooks = asRecord(candidate) as OpenCodeHooks | null;
    } catch {
      continue;
    }
    if (!hooks?.auth) continue;

    const syntheticConfig: { provider?: Record<string, Record<string, unknown>> } = {
      provider: {},
    };
    try {
      await hooks.config?.(syntheticConfig);
    } catch {
      // Optional config errors shouldn't block provider registration.
    }

    const rawProviderId = hooks.auth.provider || hooks.provider?.id || exportName;
    const providerId = sanitizeId(rawProviderId, `provider-${providers.length + 1}`);
    if (seenProviderIds.has(providerId)) continue;
    seenProviderIds.add(providerId);

    const cfgProvider = asRecord(syntheticConfig.provider?.[rawProviderId]) ??
      asRecord(Object.values(syntheticConfig.provider ?? {})[0]) ??
      {};
    const cfgOptions = asRecord(cfgProvider.options) ?? {};
    const displayName = typeof cfgProvider.name === "string" && cfgProvider.name.trim()
      ? cfgProvider.name.trim()
      : rawProviderId;
    const defaultNpm = typeof cfgProvider.npm === "string"
      ? cfgProvider.npm
      : "@ai-sdk/openai-compatible";
    const defaultApi = (typeof cfgProvider.api === "string" && cfgProvider.api) ||
      (typeof cfgOptions.baseURL === "string" ? cfgOptions.baseURL : "");
    const providerType: "openai" | "anthropic" = defaultNpm.includes("anthropic")
      ? "anthropic"
      : "openai";
    const resourceType = sanitizeId(`${providerId}-account`, `account-${providers.length + 1}`);
    const authHook = hooks.auth;

    const addMethods: ResourceAddMethod[] = [];
    for (let i = 0; i < (authHook.methods ?? []).length; i++) {
      const method = authHook.methods![i];
      if (method.type === "oauth" && typeof method.authorize === "function") {
        addMethods.push(buildOAuthMethod(providerId, method, i));
      } else if (method.type === "api") {
        addMethods.push(buildApiFormMethod(providerId, method, i));
      }
    }

    const rawConcurrency = cfgProvider.maxConcurrency ?? cfgOptions.maxConcurrency ??
      pkgMeta.maxConcurrency;
    const defaultMaxConcurrency =
      typeof rawConcurrency === "number" && Number.isInteger(rawConcurrency) && rawConcurrency > 0
        ? rawConcurrency
        : undefined;

    const checkinAction = buildCheckinAction(authHook, cfgProvider);
    const resourceSupport: ResourceSupport = {
      type: resourceType,
      displayName: {
        "zh-CN": `${displayName} 账号 / 密钥`,
        "en-US": `${displayName} Accounts / Keys`,
      },
      defaultMaxConcurrency,
      add: addMethods,
      actions: checkinAction ? [checkinAction] : [],
      import: buildImportSupport(providerId, authHook),
      present: presentOpenCodeResource,
      refresh: buildRefreshHandler(authHook, cfgProvider),
    };

    const providerSupport = buildProviderSupport({
      providerId,
      rawProviderId,
      displayName,
      providerType,
      resourceType,
      defaultNpm,
      defaultApi,
      cfgProvider,
      cfgOptions,
      authHook,
      providerHook: hooks.provider,
      chatHeadersHook: hooks["chat.headers"],
      authUpdateListeners,
    });

    providers.push(providerSupport);
    resources.push(resourceSupport);
  }

  if (providers.length === 0) {
    throw new Error("OpenCode plugin module exported no auth provider plugins");
  }
  return { providers, resources };
}
