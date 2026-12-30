import { isPluginEnabled } from "../../shared/utils/modelProvider";
import { Select } from "../../ui/Select";
import { useState, useEffect } from "react";
import { useSearchParams, Link } from "react-router-dom";
import { useQueryClient } from "@tanstack/react-query";
import { useProviderCatalog } from "../../api/providers";
import { usePlugins } from "../../api/plugins";
import { PageContent } from "../../shell/layout/PageContent";
import { usePageData } from "../../shell/ConnectionProvider";
import { Button } from "../../ui/Button";
import { TextInput } from "../../ui/FormControls";
import { readLocal, writeLocal, toggle, useExperience } from "../../app/experience";
import {
  addModels,
  candidates,
  matching,
  decision,
  settings,
  saveRules,
  type Rules,
  type Candidate,
  type Rule,
} from "./discovery";
import s from "../../shell/Experience.module.scss";
export default function DiscoveryPage() {
  const providers = useProviderCatalog(),
    plugins = usePlugins(),
    cache = useQueryClient(),
    prefs = useExperience();
  usePageData("discovery", !!providers.data);
  const [params] = useSearchParams(),
    [requestedSource, choose] = useState(params.get("provider") ?? "");
  const [data, set] = useState(settings),
    [search, filter] = useState(""),
    [checked, pick] = useState<string[]>([]),
    [view, show] = useState("new"),
    [info, note] = useState(""),
    [busy, work] = useState(false);
  useEffect(() => {
    const restored = () => {
      set(settings());
      pick([]);
      note(t("已恢复"));
    };
    window.addEventListener("discovery-restored", restored);
    return () => window.removeEventListener("discovery-restored", restored);
  }, []);
  const [expanded, expand] = useState(false),
    [memory, remember] = useState(() =>
      readLocal("ignore-prefs", { count: 0, saved: false, scope: "selected", days: 0 }),
    );
  const [scope, range] = useState(memory.scope),
    [days, period] = useState(memory.days),
    [save, retain] = useState(memory.saved),
    [keyword, edit] = useState(""),
    [prefix, series] = useState(false);
  const all = candidates(providers.providers, plugins.data ?? []),
    sources = new Map(providers.providers.map((p) => [p.id, p.name]));
  for (const plugin of (plugins.data ?? []).filter(isPluginEnabled))
    for (const channel of plugin.providers)
      sources.set(
        JSON.stringify([plugin.id, channel.id]),
        (plugin.customName || plugin.name) + (plugin.providers.length > 1 ? " · " + channel.id : ""),
      );
  const source = sources.has(requestedSource) ? requestedSource : "";
  const now = Date.now(),
    until = days ? now + days * 86400000 : 0;
  const state = (x: Candidate) => decision(x, data, now);
  const allowed = all.filter((x) => !source || x.source === source);
  const tabs = [
    ["new", t("新模型")],
    ["conflict", t("待决定")],
    ["ignored", t("已忽略")],
    ["disabled", t("已停用")],
    ["rules", t("规则")],
  ];
  const rows = (v: string) => allowed.filter((x) => state(x) === v || (v === "new" && state(x) === "auto"));
  const list = rows(view).filter((x) =>
    (x.label + " " + x.name).toLowerCase().includes(search.toLowerCase().trim()),
  );
  const chosen = list.filter((x) => checked.includes(x.key)),
    names = new Set(chosen.map((x) => x.name));
  function reset() {
    expand(false);
    pick([]);
    note("");
  }
  function commit(next: Rules, title: string) {
    try {
      saveRules(next, title);
      set(next);
      reset();
      note(title);
    } catch (e) {
      note(String(e));
    }
  }
  const rule: Rule = {
    match: prefix ? "prefix" : "contains",
    text: keyword.trim(),
    until,
    id: "preview",
    source: source || undefined,
  };
  const matches = keyword.trim() ? allowed.filter((x) => matching(x, { ...data, rules: [rule] }, now).length) : [];
  const affected =
    scope === "keyword" ? matches : scope === "selected" ? chosen : all.filter((x) => names.has(x.name));
  function ignore() {
    const next = structuredClone(data);
    if (scope === "keyword") next.rules.push({ ...rule, id: crypto.randomUUID() });
    else if (scope === "future")
      for (const text of names) next.rules.push({ text, until, id: crypto.randomUUID(), match: "name" });
    else for (const x of affected) next.ignored[x.key] = until;
    if (view === "conflict") for (const x of affected) next.ignored[x.key] = until;
    const prefs = {
      count: memory.count + 1,
      saved: save && scope === "selected",
      scope: save && scope === "selected" ? scope : "selected",
      days: save ? days : 0,
    };
    remember(prefs);
    writeLocal("ignore-prefs", prefs);
    commit(next, t("已忽略") + " · " + affected.length);
  }
  function restore() {
    const next = structuredClone(data);
    for (const x of chosen) {
      delete next.ignored[x.key];
      next.allow[x.key] = [...(next.allow[x.key] ?? []), ...matching(x, data, now).map((r) => r.id)];
    }
    commit(next, t("已恢复") + " · " + chosen.length);
  }
  async function add() {
    work(true);
    try {
      const { done, failed } = await addModels(chosen);
      pick(checked.filter((key) => !done.includes(key)));
      note([t("已添加") + " · " + done.length, ...failed].join(" · "));
      await cache.invalidateQueries();
    } finally {
      work(false);
    }
  }
  const toolbar = (
    <div className={s.stack}>
      <div className={s.actions}>
        {tabs.map(([key, label]) => (
          <Button
            key={key}
            size="small"
            variant={view === key ? "primary" : "ghost"}
            onClick={() => {
              reset();
              show(key);
            }}
          >
            {label} {key === "rules" ? data.rules.length : rows(key).length}
          </Button>
        ))}
      </div>
      <div className={s.actions}>
        <div className={s.main}>
          <TextInput
            value={search}
            onChange={(e) => {
              reset();
              filter(e.target.value);
            }}
            placeholder={t("搜索模型")}
          />
        </div>
        <div className={s.control}>
          <Select
            ariaLabel={t("供应商")}
            value={source}
            options={[
              { value: "", label: t("全部供应商") },
              ...Array.from(sources, ([value, label]) => ({ value, label })),
            ]}
            onChange={(value) => {
              reset();
              choose(value);
            }}
          />
        </div>
        {source && sources.has(source) && (
          <div className={s.control}>
            <Select
              ariaLabel={t("新模型")}
              value={data.modes[source] ?? "notice"}
              onChange={(value) => commit({ ...data, modes: { ...data.modes, [source]: value } }, t("设置已保存"))}
              options={[
                { value: "notice", label: t("提醒我") },
                { value: "auto", label: t("自动添加") },
                { value: "silent", label: t("不提醒") },
              ]}
            />
          </div>
        )}
      </div>
      {view === "rules" ? (
        <div className={s.block}>
          {data.rules.map((r) => (
            <div key={r.id} className={s.row}>
              <span className={s.main}>
                {r.source ? sources.get(r.source) ?? t("已停用") : t("全部供应商")} · {r.text}
                <small>{r.until ? new Date(r.until).toLocaleDateString() : t("长期")}</small>
              </span>
              <Button
                onClick={() => commit({ ...data, rules: data.rules.filter((x) => x.id !== r.id) }, t("删除规则"))}
              >
                {t("删除")}
              </Button>
            </div>
          ))}
          <Button
            onClick={() => {
              range("keyword");
              expand(true);
            }}
          >
            {t("添加规则")}
          </Button>
        </div>
      ) : (
        <div className={s.actions}>
          <label>
            <input
              type="checkbox"
              checked={!!list.length && chosen.length === list.length}
              onChange={() => pick(chosen.length === list.length ? [] : list.map((x) => x.key))}
            />
            {t("全选")} · {chosen.length}
          </label>
          {view === "ignored" ? (
            <Button disabled={!chosen.length} onClick={() => expand(true)}>
              {t("恢复")}
            </Button>
          ) : (
            <>
              <Button size="small" variant="primary" disabled={!chosen.length || busy} onClick={() => void add()}>
                {view === "disabled" ? t("启用") : t("添加")}
              </Button>
              <Button
                size="small"
                disabled={!chosen.length}
                onClick={() => (memory.saved && scope === "selected" && view === "new" ? ignore() : expand(true))}
              >
                {t("忽略")}
              </Button>
              <Button size="small" variant="ghost" onClick={() => expand(!expanded)}>
                {t("忽略选项")}
              </Button>
            </>
          )}
        </div>
      )}
      {expanded && (
        <div className={s.box}>
          {view === "ignored" ? (
            <div className={s.row}>
              <span className={s.main}>{t("恢复后，所选模型将不再受现有忽略规则影响。")}</span>
              <Button disabled={!chosen.length} onClick={restore}>
                {t("确认恢复")}
              </Button>
            </div>
          ) : (
            <>
              <div className={s.row}>
                <div className={s.control}>
                  <Select
                    ariaLabel={t("忽略范围")}
                    value={scope}
                    onChange={range}
                    options={[
                      { value: "selected", label: t("仅所选模型") },
                      { value: "same", label: t("所有同名模型") },
                      { value: "future", label: t("同名模型，含未来供应商") },
                      { value: "keyword", label: t("按规则忽略") },
                    ]}
                  />
                </div>
                {scope === "keyword" && (
                  <>
                    <TextInput placeholder={t("关键词")} value={keyword} onChange={(e) => edit(e.target.value)} />
                    <label>
                      <input type="checkbox" checked={prefix} onChange={(e) => series(e.target.checked)} />
                      {t("按前缀匹配")}
                    </label>
                  </>
                )}
                <div className={s.control}>
                  <Select
                    ariaLabel={t("忽略时长")}
                    value={String(days)}
                    onChange={(value) => period(Number(value))}
                    options={[0, 1, 7, 30].map((n) => ({
                      value: String(n),
                      label: n ? t("{n} 天", { n }) : t("长期"),
                    }))}
                  />
                </div>
              </div>
              <div className={s.row}>
                <span className={s.main}>
                  {t("已有模型保持不变")} · {affected.length}
                  <small>
                    {affected
                      .slice(0, 6)
                      .map((x) => x.name)
                      .join(", ")}
                  </small>
                </span>
                {scope === "selected" && (
                  <label>
                    <input type="checkbox" checked={save} onChange={(e) => retain(e.target.checked)} />
                    {memory.count + 1 >= prefs.prompt ? t("下次直接按此设置忽略？") : t("记住我的选择")}
                  </label>
                )}
                <Button disabled={scope === "keyword" ? !keyword.trim() : !affected.length} onClick={ignore}>
                  {t("确认忽略")}
                </Button>
              </div>
            </>
          )}
        </div>
      )}
      {info && (
        <div role="status">
          {info} · <Link to="/history">{t("操作历史")}</Link>
        </div>
      )}
      {view === "conflict" && <p>{t("自动添加与忽略规则冲突，已暂停添加。")}</p>}
      {!list.length && view !== "rules" && <div className={s.sub}>{t("暂无记录")}</div>}
    </div>
  );
  return (
    <PageContent
      title={t("新模型")}
      sections={[
        { key: "tools", estimatedHeight: 150, content: toolbar },
        ...list.map((x, i) => ({
          key: x.key,
          estimatedHeight: 56,
          content: (
            <label className={s.row}>
              <input
                type="checkbox"
                checked={checked.includes(x.key)}
                onChange={() => pick(toggle(checked, x.key))}
              />
              <span className={s.main}>
                {x.name}
                <small>
                  {x.label}{" "}
                  {matching(x, data, now)
                    .map((r) => r.text)
                    .join(", ")}
                </small>
              </span>
              {(!i || list[i - 1].source !== x.source) && (
                <Button
                  size="small"
                  variant="ghost"
                  onClick={() => pick(list.filter((m) => m.source === x.source).map((m) => m.key))}
                >
                  {t("选择此供应商")}
                </Button>
              )}
            </label>
          ),
        })),
      ]}
    />
  );
}
