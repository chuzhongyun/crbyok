import type { LocalizedText } from "../plugin.ts";
import type {
  ResourceAction,
  ResourceMetric,
  ResourcePatch,
  ResourceSnapshot,
  ResourceView,
} from "../resource.ts";
import {
  asJson,
  asRecord,
  finiteNumber,
  formatCompactNumber,
  type OpenCodeAuthHook,
} from "./types.ts";

function parseTimeMs(value: unknown): number | undefined {
  if (typeof value === "number" && Number.isFinite(value) && value > 0) {
    return value < 1e12 ? Math.round(value * 1000) : Math.round(value);
  }
  if (typeof value === "string" && value.trim()) {
    const parsed = Date.parse(value.trim());
    if (Number.isFinite(parsed) && parsed > 0) return Math.round(parsed);
  }
  return undefined;
}

export function stampUsage(usage: Record<string, unknown>): Record<string, unknown> {
  return {
    ...usage,
    fetchedAtMs: Date.now(),
  };
}

export function usageMetricsFromObject(usage: Record<string, unknown>): ResourceMetric[] {
  const metrics: ResourceMetric[] = [];
  if (typeof usage.error === "string" && usage.error.trim() && usage.signIn !== "expired") {
    metrics.push({
      id: "usage-error",
      label: { "zh-CN": "提示", "en-US": "Notice" },
      unit: "text",
      value: 0,
      display: usage.error.trim(),
      aside: true,
    });
  }
  if (typeof usage.balance === "string" && usage.balance.trim()) {
    metrics.push({
      id: "balance",
      label: { "zh-CN": "余额", "en-US": "Balance" },
      unit: "text",
      value: 0,
      display: usage.balance.trim(),
    });
  }
  const windows = Array.isArray(usage.windows) ? usage.windows : [];
  for (let i = 0; i < windows.length; i++) {
    const win = asRecord(windows[i]);
    if (!win) continue;
    const rawLabel =
      (typeof win.name === "string" && win.name.trim()) ||
      (typeof win.label === "string" && win.label.trim()) ||
      `Window ${i + 1}`;
    const unitLabel = typeof win.unit === "string" && win.unit.trim() ? win.unit.trim() : undefined;
    const display = typeof win.display === "string" && win.display.trim()
      ? win.display.trim()
      : undefined;
    const aside = win.aside === true ? true : undefined;
    const resetAtMs = parseTimeMs(win.resetsAt);
    const runsOutAtMs = parseTimeMs(win.runsOutAt);
    const runsOut = finiteNumber(win.runsOut);
    const walletBalance = finiteNumber(win.balance);
    const amount = finiteNumber(win.amount);
    const limit = finiteNumber(win.limit);

    if (walletBalance !== undefined) {
      metrics.push({
        id: `window-${i}`,
        label: rawLabel,
        unit: "text",
        value: 0,
        unitLabel,
        display: display ??
          (unitLabel
            ? `${formatCompactNumber(walletBalance)} ${unitLabel}`
            : formatCompactNumber(walletBalance)),
        aside,
        resetAtMs,
        runsOutAtMs,
        runsOut,
      });
      continue;
    }

    if (aside && display && amount === undefined && limit === undefined) {
      metrics.push({
        id: `window-${i}`,
        label: rawLabel,
        unit: "text",
        value: 0,
        unitLabel,
        display,
        aside: true,
        resetAtMs,
        runsOutAtMs,
        runsOut,
      });
      continue;
    }

    const usedPct = finiteNumber(win.used) ?? finiteNumber(win.usedPercent);
    const remainingPct = finiteNumber(win.remainingPercent) ??
      (usedPct !== undefined
        ? Math.max(0, Math.min(100, 100 - usedPct))
        : (amount !== undefined && limit !== undefined && limit > 0
          ? Math.max(0, Math.min(100, (1 - amount / limit) * 100))
          : undefined));

    if (remainingPct !== undefined) {
      metrics.push({
        id: `window-${i}`,
        label: rawLabel,
        unit: "percent",
        value: Math.round(remainingPct * 10) / 10,
        resetAtMs,
        amount,
        limit: limit !== undefined && limit > 0 ? limit : undefined,
        unitLabel,
        display,
        aside,
        runsOutAtMs,
        runsOut,
      });
      continue;
    }

    if (display) {
      metrics.push({
        id: `window-${i}`,
        label: rawLabel,
        unit: "text",
        value: 0,
        unitLabel,
        display,
        aside,
        resetAtMs,
        runsOutAtMs,
        runsOut,
      });
    }
  }
  if (typeof usage.remaining === "number" && Number.isFinite(usage.remaining) && metrics.length === 0) {
    metrics.push({
      id: "remaining",
      label: { "zh-CN": "剩余额度", "en-US": "Remaining" },
      unit: "count",
      value: usage.remaining,
    });
  }
  return metrics;
}

export function presentOpenCodeResource(resource: ResourceSnapshot): ResourceView {
  const data = asRecord(resource.privateData) ?? {};
  const name =
    (typeof data.email === "string" && data.email.trim()) ||
    (typeof data.name === "string" && data.name.trim()) ||
    (typeof data.accountId === "string" && data.accountId.trim()) ||
    (typeof data.userId === "string" && data.userId.trim()) ||
    resource.key;
  const usage = asRecord(data._crbyokUsage);
  const plan = typeof usage?.plan === "string" ? usage.plan : undefined;
  return {
    displayName: name,
    description: plan ?? (data.type === "api" ? "API Key" : "OAuth"),
    metrics: usage ? usageMetricsFromObject(usage) : [],
  };
}

export function summarizeCheckinDescription(raw: unknown): LocalizedText {
  if (typeof raw === "string" && raw.trim()) {
    return raw.trim();
  }
  const obj = asRecord(raw);
  if (!obj) {
    return { "zh-CN": "签到已完成", "en-US": "Check-in completed" };
  }
  const parts: string[] = [];
  const message =
    (typeof obj.message === "string" && obj.message.trim()) ||
    (typeof obj.summary === "string" && obj.summary.trim()) ||
    (typeof obj.error === "string" && obj.error.trim()) ||
    "";
  if (message) parts.push(message);
  const awarded = finiteNumber(obj.awarded) ?? finiteNumber(obj.points) ?? finiteNumber(obj.gained);
  if (awarded !== undefined) {
    parts.push(`+${formatCompactNumber(awarded)}`);
  }
  if (typeof obj.balance === "string" && obj.balance.trim()) {
    parts.push(obj.balance.trim());
  }
  if (parts.length > 0) {
    return parts.join(" · ");
  }
  if (typeof obj.status === "string" && obj.status.trim()) {
    return obj.status.trim();
  }
  return obj.ok === false
    ? { "zh-CN": "签到未成功，请稍后重试", "en-US": "Check-in did not succeed" }
    : { "zh-CN": "签到已完成", "en-US": "Check-in completed" };
}

export function buildCheckinAction(
  authHook: OpenCodeAuthHook,
  cfgProvider: Record<string, unknown>,
): ResourceAction | null {
  if (typeof authHook.checkin !== "function") return null;
  return {
    id: "checkin",
    displayName: { "zh-CN": "立即签到", "en-US": "Check in" },
    description: {
      "zh-CN": "触发该账号的每日签到/领取任务，并刷新最新余额",
      "en-US": "Run daily check-in for this account and refresh usage",
    },
    target: "resource",
    destructive: false,
    async run(resource: ResourceSnapshot) {
      let current = { ...(asRecord(resource.privateData) ?? {}) };
      if (typeof authHook.refresh === "function" && current.type === "oauth") {
        try {
          const refreshed = await authHook.refresh(current);
          if (refreshed && typeof refreshed === "object") {
            current = { ...current, ...refreshed };
          }
        } catch {
          // Proceed to check-in with existing credentials if token refresh fails.
        }
      }
      const rawResult = await authHook.checkin!(async () => current, cfgProvider);
      const description = summarizeCheckinDescription(rawResult);
      if (typeof authHook.usage === "function") {
        try {
          const usage = await authHook.usage(async () => current, cfgProvider);
          if (usage && typeof usage === "object" && usage.signIn !== "expired") {
            current._crbyokUsage = stampUsage(usage);
            if (typeof usage.user === "string" && usage.user.trim()) {
              current.name = usage.user.trim();
            }
          }
        } catch {
          // Best-effort refresh after check-in.
        }
      }
      return {
        title: { "zh-CN": "签到结果", "en-US": "Check-in Result" },
        description,
        cards: [],
        patch: {
          privateData: asJson(current),
          state: { status: "ready" as const },
        },
      };
    },
  };
}

export function buildRefreshHandler(
  authHook: OpenCodeAuthHook,
  cfgProvider: Record<string, unknown>,
): ((resource: ResourceSnapshot) => Promise<ResourcePatch>) | undefined {
  if (typeof authHook.usage !== "function" && typeof authHook.refresh !== "function") {
    return undefined;
  }
  return async (resource: ResourceSnapshot): Promise<ResourcePatch> => {
    let current = { ...(asRecord(resource.privateData) ?? {}) };
    if (typeof authHook.refresh === "function" && current.type === "oauth") {
      const refreshed = await authHook.refresh(current);
      if (refreshed && typeof refreshed === "object") {
        current = { ...current, ...refreshed };
      }
    }
    if (typeof authHook.usage === "function") {
      const usage = await authHook.usage(async () => current, cfgProvider);
      if (usage && typeof usage === "object") {
        if (usage.signIn === "expired") {
          return {
            privateData: asJson(current),
            state: {
              status: "invalid",
              message: typeof usage.error === "string" ? usage.error : "Sign-in expired",
            },
          };
        }
        current._crbyokUsage = stampUsage(usage);
        if (typeof usage.user === "string" && usage.user.trim()) {
          current.name = usage.user.trim();
        }
      }
    }
    return {
      privateData: asJson(current),
      state: { status: "ready" },
    };
  };
}
