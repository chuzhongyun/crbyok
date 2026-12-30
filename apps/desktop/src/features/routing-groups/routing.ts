import type {
  RoutePreviewInput,
  RouteStrategy,
  RouteEntry,
  RouteTrace,
  RoutingGroup,
  RoutingMember,
} from "../../api/generated";

export function entryLabels(): Record<RouteEntry, string> {
  return {
    cursor: "Cursor",
    codex: "Codex",
    claude_code: "Claude Code",
    claude_desktop: "Claude Desktop",
    grok_cli: "Grok CLI",
    external_api: t("外部 API"),
  };
}

export function reasonLabel(code: string) {
  const labels: Record<string, string> = {
    linked: t("关联组已变更"),
    rule: t("规则已排除"),
    manual: t("未选为固定模型"),
    busy: t("并发已满"),
    images: t("不支持图片输入"),
    no_account: t("未配置账号"),
    invalid_account: t("无可用账号"),
    resource: t("账号不可用"),
    bound_account: t("原账号不可用"),
    ready: t("可用"),
    cooldown: t("冷却中"),
    disabled: t("已停用"),
    unavailable: t("不可用"),
    destination: t("需重新授权"),
    credential: t("缺少密钥"),
    permission: t("未授权此入口"),
    context: t("上下文不足"),
    output: t("超出输出上限"),
    effort: t("推理等级不支持"),
    slow: t("首响应超时"),
    "429": t("请求限流"),
    "502": t("网关错误"),
    "503": t("服务暂不可用"),
    "504": t("网关超时"),
    connect: t("连接失败"),
    locked: t("已锁定其他成员"),
    revoked: t("授权已撤销"),
    budget: t("已达尝试上限"),
    privacy: t("脱敏策略不允许"),
    completed: t("成功"),
    cancelled: t("已取消"),
    error: t("失败"),
    running: t("进行中"),
    unbound: t("缺少原会话绑定"),
  };
  return labels[code] ?? code;
}

export function reorder(members: RoutingMember[], from: number, to: number) {
  if (from === to || from < 0 || to < 0 || from >= members.length || to >= members.length) return members;
  const next = [...members];
  next.splice(to, 0, ...next.splice(from, 1));
  return next;
}

export function selectMembers(group: RoutingGroup, ids: string[]) {
  const kept = group.members.filter((m) => ids.includes(m.model_id));
  const added = ids.filter((id) => !kept.some((m) => m.model_id === id));
  return [...kept, ...added.map((model_id) => ({ model_id, enabled: true, destination: "" }))];
}

export function summarize(recent: RouteTrace[]) {
  const calls = recent.filter((r) => !r.test && r.status !== "running" && r.status !== "cancelled");
  const attempts = calls.map((c) => c.steps.filter((s) => !!s.call_id));
  let switches = 0,
    accounts = 0;
  for (const steps of attempts) {
    for (let i = 1; i < steps.length; i++) {
      if (steps[i].model_id === steps[i - 1].model_id) accounts++;
      else switches++;
    }
  }
  return {
    count: calls.length,
    success: calls.filter((c) => c.status === "completed").length,
    switches,
    accounts,
    average: calls.length
      ? Math.round(calls.reduce((sum, c) => sum + c.duration_ms, 0) / calls.length)
      : null,
  };
}

export function strategyOptions(): { value: RouteStrategy; label: string; hint: string }[] {
  return [
    { value: "quota", label: t("额度优先"), hint: t("额度充足时优先使用最早重置的账号。") },
    { value: "ordered", label: t("按顺序"), hint: t("先用第一个模型，失败时依次尝试后面的模型。") },
    { value: "drain", label: t("用尽再换"), hint: t("持续使用当前模型，额度用尽或不可用时换下一个。") },
    { value: "pace_drain", label: t("到期前依次用完"), hint: t("按重置时间逐个使用可用模型。") },
    { value: "rotate", label: t("轮流"), hint: t("每个新回合换一个模型，工具回传留在原模型。") },
    { value: "usage", label: t("用量少的优先"), hint: t("剩余额度百分比高的模型排在前面。") },
    { value: "pace", label: t("到期前优先使用"), hint: t("优先消耗即将重置且剩余额度较多的账号。") },
    { value: "free", label: t("免费优先"), hint: t("优先使用标记为免费的模型。") },
    { value: "fast", label: t("速度优先"), hint: t("按近期首个有效响应的耗时排序。") },
    { value: "cheap", label: t("价格最低优先"), hint: t("按成员设置的参考单价从低到高排序。") },
    { value: "expiring", label: t("免费额度到期优先"), hint: t("免费模型中，最早重置的排在前面。") },
    {
      value: "free_cheap",
      label: t("先免费再最低价"),
      hint: t("先按到期时间用免费模型，再按价格选择付费模型。"),
    },
    { value: "fit", label: t("小上下文优先"), hint: t("优先使用能容纳本次请求的最小上下文。") },
    { value: "weighted", label: t("按权重"), hint: t("按各模型的权重平滑分配新回合。") },
    { value: "manual", label: t("手动"), hint: t("只用选定模型，允许换账号。规则暂停。") },
  ];
}

export type UsedSlug = { slug: string; id?: string };

export function slugFor(name: string, groups: UsedSlug[]) {
  const base =
    name
      .trim()
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .slice(0, 60)
      .replace(/^-|-$/g, "") || "group";
  const used = new Set(groups.map((g) => g.slug));
  let slug = base;
  for (let i = 2; used.has(slug); i++) slug = base + "-" + i;
  return slug;
}

export function draftGroup(name: string, groups: UsedSlug[], ids: string[] = []): RoutingGroup {
  return {
    name,
    slug: slugFor(name, groups),
    enabled: true,
    entries: ["cursor"],
    strategy: "quota",
    policy: { affinity: "auto", rules: [] },
    members: ids.map((model_id) => ({ model_id, enabled: true, destination: "" })),
  };
}

export function previewInput(group: RoutingGroup, entry = group.entries[0] ?? "cursor"): RoutePreviewInput {
  return { group, entry, images: false, tools: false, input_tokens: 0, output_tokens: 0, effort: "" };
}

export function withMembers(g: RoutingGroup, members: RoutingMember[]): RoutingGroup {
  const ids = new Set(members.map((m) => m.model_id));
  const rules = (g.policy?.rules ?? [])
    .map((r) => ({ ...r, targets: r.targets?.filter((id) => ids.has(id)) }))
    .filter((r) => r.targets?.length);
  return {
    ...g,
    members,
    manual_target:
      g.manual_target && members.some((m) => m.model_id === g.manual_target && m.enabled)
        ? g.manual_target
        : null,
    policy: {
      ...g.policy,
      rules,
      classifier: members.some((m) => m.enabled && m.model_id === g.policy?.classifier)
        ? g.policy?.classifier
        : "",
    },
  };
}

export function matchesPattern(input: string, pattern: string) {
  const parts = pattern.trim().toLowerCase().split("*");
  const value = input.toLowerCase();
  if (!pattern.trim() || !value.startsWith(parts[0]) || !value.endsWith(parts.at(-1)!)) return false;
  if (parts.length === 1) return value === parts[0];
  let at = parts[0].length;
  for (const part of parts.slice(1, -1)) {
    const i = value.indexOf(part, at);
    if (i < 0) return false;
    at = i + part.length;
  }
  return at <= value.length - parts.at(-1)!.length;
}

export function routeResult(trace: RouteTrace) {
  const attempts = trace.steps.filter((step) => step.call_id);
  const success = attempts.find((step) => step.reason === "completed");
  if (success) return t("由 {model} 完成", { model: success.label.split(" / ").at(-1)! });
  return reasonLabel(attempts.at(-1)?.reason ?? trace.status);
}

export function suggestions(
  items: { id: string; model: string; provider: string }[],
  groups: RoutingGroup[],
) {
  const same = new Map<string, typeof items>();
  for (const item of items) {
    const key = item.model.trim().toLowerCase();
    if (!key) continue;
    const matches = same.get(key) ?? [];
    if (!matches.some((x) => x.provider === item.provider)) matches.push(item);
    same.set(key, matches);
  }
  return [...same.values()].filter(
    (matches) =>
      matches.length > 1 &&
      !groups.some((g) => matches.every((x) => g.members.some((m) => m.model_id === x.id))),
  );
}

// Only carry an existing approval across edits that keep or narrow its scope.
// This also applies while the entire group or one of its members is switched off.
export function retainApprovals(group: RoutingGroup, previous?: RoutingGroup): RoutingGroup {
  const expanded = group.entries.some((e) => !previous?.entries.includes(e));
  return {
    ...group,
    members: group.members.map((member) => {
      const old = previous?.members.find((m) => m.model_id === member.model_id);
      const before = old?.options?.accounts ?? [];
      const after = member.options?.accounts ?? [];
      const accountScopeExpanded =
        before.length > 0 && (!after.length || after.some((id) => !before.includes(id)));
      if (expanded || accountScopeExpanded || old?.destination !== member.destination)
        return { ...member, destination: "" };
      return member;
    }),
  };
}

// A newly configured supplier can extend a group of equivalent models only after review.
export function sharedModel(group: RoutingGroup, list: { id: string }[]) {
  return group.members.length > 0 && group.members.every((m) => list.some((v) => v.id === m.model_id));
}
