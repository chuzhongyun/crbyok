import { isPluginEnabled } from "../../shared/utils/modelProvider";
import { Select } from "../../ui/Select";
import { ShortcutGroup, ShortcutLink } from "../../shell/Shortcuts";
import { navRemoteIcon, lockKeyholeIcon, navPluginsIcon } from "../../ui/icons";
import { useEffect, useState } from "react";
import { useNavigate } from "react-router-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { controlApi } from "../../api/client";
import { useApiScope } from "../../app/ApiScope";
import { useProviderCatalog, useCreateProvider } from "../../api/providers";
import { usePlugins } from "../../api/plugins";
import { useRoutingGroups } from "../../api/routingGroups";
import { useSidebarClients, useSaveSidebarClients } from "../../api/sidebarClients";
import { useStorageQuota, useUpdateStorageQuota } from "../../api/storage";
import {
  useClaudeDesktopHarness,
  useClaudeCodeHarness,
  useCodexHarness,
  useCursorHarness,
  useSetCursorEnabled,
  useSetCodexEnabled,
  useSetClaudeCodeEnabled,
  useSetClaudeDesktopEnabled,
  useUpdateCodexHarnessConfig,
  useUpdateClaudeCodeHarnessConfig,
  useUpdateClaudeDesktopHarnessConfig,
} from "../../api/harness";
import type { HarnessClient, ModelType } from "../../api/generated";
import { clientStatus } from "../../shell/sidebarClients/model";
import { useHarnessClientList, harnessRoutes } from "../../shared/harnessClients";
import { PageContent } from "../../shell/layout/PageContent";
import { PageActions } from "../../shell/PageActions";
import { usePageData } from "../../shell/ConnectionProvider";
import { toggle } from "../../app/experience";
import { useDraftGuard } from "../../routes/useDestination";
import { Icon } from "../../ui/Icon";
import { checkIcon } from "../../ui/icons";
import { Button } from "../../ui/Button";
import { TextInput } from "../../ui/FormControls";
import { ModelSelect } from "../../ui/ModelSelect";
import { Modal } from "../../ui/Modal";
import { useMessage } from "../../ui/message";
import { modelRows } from "../models/catalog";
import { useModelTests } from "../models/useModelTests";
import { resolveCallClient, callModelLabel } from "../calls/callSource";
import { actualCalls } from "../calls/grouping";
import { CursorCaCard } from "../harnesses/cursor/CursorCaCard";
import { InitialSettings } from "./InitialSettings";
import { instanceKey } from "../../api/keys";
import { initialSetup, resumeSetup, rememberSetup, skip, recommendations, type Setup } from "./progress";
import s from "../../shell/Experience.module.scss";

export default function SetupPage() {
  const nav = useNavigate(),
    message = useMessage(),
    scope = useApiScope(),
    cache = useQueryClient();
  const clients = useHarnessClientList(),
    sidebar = useSidebarClients(),
    pin = useSaveSidebarClients();
  const queries = {
    cursor: useCursorHarness(),
    codex: useCodexHarness(),
    claude_code: useClaudeCodeHarness(),
    claude_desktop: useClaudeDesktopHarness(),
  };
  const enable = {
    cursor: useSetCursorEnabled(),
    codex: useSetCodexEnabled(),
    claude_code: useSetClaudeCodeEnabled(),
    claude_desktop: useSetClaudeDesktopEnabled(),
  };
  const map = {
    codex: useUpdateCodexHarnessConfig(),
    claude_code: useUpdateClaudeCodeHarnessConfig(),
    claude_desktop: useUpdateClaudeDesktopHarnessConfig(),
  };
  const catalog = useProviderCatalog(),
    plugins = usePlugins(),
    groups = useRoutingGroups(),
    create = useCreateProvider(),
    quota = useStorageQuota(),
    setQuota = useUpdateStorageQuota();
  usePageData("setup", !!sidebar.data);
  const [d, set] = useState(() => resumeSetup() ?? initialSetup),
    [secret, setSecret] = useState(""),
    [busy, working] = useState(false),
    [error, fail] = useState(""),
    [testing, test] = useState<string[] | null>(null);
  const [view, show] = useState("all"),
    [search, find] = useState(""),
    [rank, score] = useState("balanced");
  const tests = useModelTests(),
    [report, result] = useState<Record<string, string>>({});
  const release = useDraftGuard(busy, "busy");
  const patch = (diff: Partial<Setup>) => {
    fail("");
    set((current) => ({ ...current, ...diff }));
  };
  useEffect(() => {
    if (!rememberSetup(d)) fail(t("无法保存草稿"));
  }, [d]);
  const state = (id: HarnessClient) => clientStatus(queries[id]);
  const names = d.clients.map((id) => clients.find((c) => c.id === id)?.label).join("、");
  const targets = clients.filter((c) => d.clients.includes(c.id));
  const items = modelRows(catalog.providers, plugins.data ?? [], groups.data?.items ?? []).filter(
    (m) => !m.issue && !m.image && d.clients.every((c) => m.clients.includes(c)),
  );
  const options = [
    ...(groups.data?.items ?? [])
      .filter((g) => g.enabled && g.id && d.clients.every((c) => g.entries.includes(c)))
      .map((g) => ({ value: g.id!, label: g.name, group: t("路由组") })),
    ...items.map((m) => ({ value: m.id, label: m.name, group: m.source })),
  ];
  const usable = d.selected.filter((id) => options.some((x) => x.value === id));
  const active = d.clients.some((c) => !!d.completed[c]);
  const verify = useQuery({
    queryKey: [...instanceKey(scope), "verification", d.completed],
    queryFn: ({ signal }) => controlApi.callsList({ limit: 30 }, { signal }),
    enabled: active,
    refetchInterval: active ? 4000 : false,
  });
  const [advanced, setAdvanced] = useState(false);
  const [confirm, ask] = useState(false);
  const errors = async (action: () => Promise<void>) => {
    if (busy) return;
    fail("");
    working(true);
    try {
      await action();
    } catch (e) {
      fail(String(e));
    } finally {
      working(false);
    }
  };
  const finish = () => {
    release();
    skip();
    nav("/", { replace: true });
  };
  async function discover() {
    if (!secret.trim()) throw Error(t("填写 API Key"));
    const { models } = await controlApi.modelsDiscover({ api_key: secret, base_url: d.url, type: d.protocol });
    const chosen = recommendations(models, rank);
    patch({ discovered: models, chosen });
    if (!models.length) fail(t("没有匹配的结果"));
  }
  async function saveSource() {
    if (!secret.trim()) throw Error(t("填写 API Key"));
    const data = await create.mutateAsync({
      type: d.protocol,
      name: d.name.trim(),
      base_url: d.url.trim(),
      api_key: secret,
      enabled: true,
      discovered_models: d.discovered,
      models: d.chosen.map((model_id) => ({ model_id })),
    });
    const created = data.items.find(
      (p) => !catalog.providers.some((old) => old.id === p.id) && p.name === d.name.trim(),
    );
    setSecret("");
    patch({
      source: "existing",
      selected: created?.models.map((m) => m.id) ?? [],
      chosen: [],
      discovered: [],
      step: d.mode === "quick" ? 1 : 2,
    });
    message(t("供应商配置已保存"));
  }
  async function apply() {
    ask(false);
    if (!sidebar.data || !usable.length) return;
    if (quota.data?.enabled && quota.data.configured_limit_bytes === null)
      await setQuota.mutateAsync(quota.data.suggested_limit_bytes);
    await pin.mutateAsync(
      sidebar.data.items.map((i) => ({
        ...i,
        visible: d.clients.includes(i.client) || (!sidebar.data.pending && i.visible),
      })),
    );
    const completed = { ...d.completed },
      reasons: Record<string, string> = {};
    for (const id of d.clients) {
      if (completed[id] && state(id).taken) continue;
      try {
        const current = queries[id].data;
        if (!current || state(id).attention) throw Error(t("请检查接管状态"));
        if (id !== "cursor") {
          const config = queries[id].data!.config;
          if (config.default_model_id !== usable[0])
            await map[id].mutateAsync({ ...config, default_model_id: usable[0] });
        }
        if (!state(id).taken) await enable[id].mutateAsync(true);
        const checked = await queries[id].refetch();
        if (!clientStatus(checked).taken) throw Error(t("请检查接管状态"));
        completed[id] = Date.now();
        patch({ completed: { ...completed } });
      } catch (e) {
        reasons[id] = String(e);
      }
    }
    result(reasons);
    patch({ step: 4, completed });
    void cache.invalidateQueries({ queryKey: [...instanceKey(scope), "verification"] });
  }
  const begin = () => {
    patch({ step: d.mode === "smart" && options.length && d.source === "existing" ? 2 : 1 });
  };
  const modes = [
    ["smart", t("智能引导"), t("检测现有配置，只补缺少的步骤")],
    ["step", t("逐步引导"), t("逐项设置，随时查看说明")],
    ["quick", t("快速配置"), t("在同一页完成配置")],
  ] as const;
  const guide = (
    <div className={s.stack}>
      <div className={s.heading}>
        <strong>{t("选择使用场景")}</strong>
        <span className={s.sub}>{t("可多选，接入后仍可添加客户端")}</span>
      </div>
      <div className={s.actions}>
        {[...clients]
          .sort(
            (a, b) => Number(state(b.id).detection === "detected") - Number(state(a.id).detection === "detected"),
          )
          .map((c) => (
            <button
              className={s.choice}
              key={c.id}
              aria-pressed={d.clients.includes(c.id)}
              onClick={() => patch({ clients: toggle(d.clients, c.id) })}
            >
              <span className={s.choiceTop}>
                {typeof c.icon === "string" ? (
                  <Icon src={c.icon} size="1.7em" />
                ) : (
                  <Icon icon={c.icon} size="1.7em" />
                )}
                <span aria-hidden="true" className={s.check}>
                  {d.clients.includes(c.id) && <Icon icon={checkIcon} size="1em" />}
                </span>
              </span>
              <strong>{c.label}</strong>
              <span className={s.sub}>
                {state(c.id).taken
                  ? t("已接管")
                  : state(c.id).detection === "detected"
                    ? t("已安装")
                    : t("未检测到")}
              </span>
            </button>
          ))}
      </div>
      <strong>{t("其他用途")}</strong>
      <ShortcutGroup>
        <ShortcutLink to="/api-service" icon={lockKeyholeIcon}>{t("API 服务")}</ShortcutLink>
        <ShortcutLink to="/remote" icon={navRemoteIcon}>{t("远程控制")}</ShortcutLink>
      </ShortcutGroup>
    </div>
  );
  const modeBar = (
    <div className={s.actions}>
      {modes.map(([key, title, hint]) => (
        <button
          key={key}
          className={s.choice}
          aria-pressed={d.mode === key}
          onClick={() => patch({ mode: key, step: d.step && key === "quick" ? 1 : d.step })}
        >
          <span className={s.heading}>
            <strong>{title}</strong>
            {d.mode === key && <Icon icon={checkIcon} size="1.15em" />}
          </span>
          <span className={s.sub}>{hint}</span>
        </button>
      ))}
    </div>
  );
  const recommended = recommendations(d.discovered, rank);
  const list = d.discovered.filter(
    (id) =>
      id.toLowerCase().includes(search.toLowerCase()) &&
      (search || view === "all" || (view === "selected" ? d.chosen : recommended).includes(id)),
  );
  const source = (
    <div className={s.block}>
      <strong>{t("模型来源")}</strong>
      <div className={s.actions}>
        {(
          [
            ["existing", t("已有配置")],
            ["key", t("填写 API Key")],
            ["plugin", t("登录账号")],
          ] as const
        ).map(([id, title]) => (
          <Button key={id} variant={d.source === id ? "primary" : "ghost"} onClick={() => patch({ source: id })}>
            {title}
          </Button>
        ))}
        <ShortcutLink to="/providers?new=1">{t("按服务添加")}</ShortcutLink>
      </div>
      {d.source === "plugin" ? (
        <>
          <p>
            {t("在服务商页面授权后，本机插件会转发请求。请先检查插件来源与请求地址。原生登录请在客户端内完成。")}
          </p>
          <ShortcutGroup>
            <ShortcutLink icon={navPluginsIcon} to="/plugins">{t("插件管理")}</ShortcutLink>
            {plugins.data?.filter(isPluginEnabled).map((p) => (
              <ShortcutLink key={p.id} to={"/providers?plugin=" + encodeURIComponent(p.id) + "&tab=accounts"}>
                {p.name}
              </ShortcutLink>
            ))}
          </ShortcutGroup>
        </>
      ) : d.source === "key" ? (
        <>
          <div className={s.actions}>
            <TextInput
              placeholder={t("供应商名称")}
              value={d.name}
              onChange={(e) => patch({ name: e.target.value })}
            />
            <div className={s.control}>
              <Select
                ariaLabel={t("协议")}
                value={d.protocol}
                onChange={(value) => patch({ protocol: value as ModelType, discovered: [], chosen: [] })}
                options={["openai", "anthropic", "gemini"].map((value) => ({ value, label: value }))}
              />
            </div>
          </div>
          <TextInput
            placeholder="https://api.example.com/v1"
            value={d.url}
            onChange={(e) => {
              setSecret("");
              patch({ url: e.target.value, discovered: [], chosen: [] });
            }}
          />
          <TextInput
            placeholder="API Key"
            type="password"
            autoComplete="off"
            value={secret}
            onChange={(e) => setSecret(e.target.value)}
          />
          <span className={s.sub}>{t("未保存的密钥仅在本次配置中使用。请核对请求地址。")}</span>
          <div className={s.actions}>
            <Button disabled={!d.url || !secret.trim()} onClick={() => void errors(discover)}>
              {t("获取模型")}
            </Button>
            <Button disabled={!d.name.trim() || !d.url || !secret.trim()} onClick={() => void errors(saveSource)}>
              {d.chosen.length ? t("保存供应商和已选模型") : t("仅保存供应商")}
            </Button>
          </div>
          {!!d.discovered.length && (
            <>
              <div className={s.actions}>
                <TextInput placeholder={t("搜索模型")} value={search} onChange={(e) => find(e.target.value)} />
                {[
                  ["all", t("全部模型")],
                  ["recommended", t("推荐")],
                  ["selected", t("已选")],
                ].map(([key, label]) => (
                  <Button variant={key === view ? "primary" : "ghost"} key={key} onClick={() => show(key)}>
                    {label}
                  </Button>
                ))}
                <div className={s.control}>
                  <Select
                    ariaLabel={t("推荐方式")}
                    value={rank}
                    onChange={(value) => {
                      score(value);
                      show("recommended");
                    }}
                    options={[
                      { value: "balanced", label: t("综合均衡") },
                      { value: "speed", label: t("速度优先") },
                      { value: "quality", label: t("效果优先") },
                      { value: "cost", label: t("省钱优先") },
                    ]}
                  />
                </div>
              </div>
              <div className={s.actions}>
                {list.map((id) => (
                  <label key={id}>
                    <input
                      type="checkbox"
                      checked={d.chosen.includes(id)}
                      onChange={() => patch({ chosen: toggle(d.chosen, id) })}
                    />
                    {id}
                    {recommended.includes(id) && " · " + t("推荐")}
                  </label>
                ))}
              </div>
              <small>{t("根据模型名称和系列推荐，实际价格与能力以供应商为准。")}</small>
            </>
          )}
        </>
      ) : !options.length ? (
        <ShortcutLink to="/providers">{t("添加供应商")}</ShortcutLink>
      ) : null}
      <details>
        <summary>{t("还没有账号？")}</summary>
        <p>
          {t(
            "可以登录已有订阅，或到服务商控制台创建密钥，复制服务地址和密钥后选择填写 API Key。也可以跳过，稍后再配置。",
          )}
        </p>
      </details>
    </div>
  );
  const select = (
    <div className={s.block}>
      <strong>{t("选择模型")}</strong>
      <ModelSelect
        mode="multiple"
        searchable
        label={t("选择模型")}
        options={options}
        value={usable}
        onChange={(selected) => patch({ selected, completed: {} })}
      />
      <div className={s.actions}>
        <Button
          disabled={!items.length}
          onClick={() => test(usable.filter((id) => items.some((m) => m.id === id)))}
        >
          {t("测试模型")}
        </Button>
        <ShortcutLink to="/models">{t("模型管理")}</ShortcutLink>
        <ShortcutLink to="/routing-groups">{t("路由组")}</ShortcutLink>
      </div>
    </div>
  );
  const preview = (
    <div className={s.box}>
      <div className={s.row}>
        {names} · {usable.map((id) => options.find((x) => x.value === id)?.label).join("、")}
      </div>
      <div className={s.row}>
        {t(
          "将固定所选客户端并开启接管。Cursor 在客户端中选择模型，其他客户端使用所选首个模型作为默认值。不会停用其他模型。",
        )}
      </div>
      {quota.data?.enabled && quota.data.configured_limit_bytes === null && (
        <div className={s.row}>
          {t("建议存储上限")} · {(quota.data.suggested_limit_bytes / 1073741824).toFixed(1)} GiB
        </div>
      )}
    </div>
  );
  const needsCA = d.clients.includes("cursor") && queries.cursor.data?.ca !== "ready";
  const quick = d.mode === "quick",
    canApply = !!usable.length && !!targets.length && !!sidebar.data;
  const verification = (
    <div className={s.stack}>
      <strong>{t("从客户端发送消息验证，可能产生费用")}</strong>
      <div className={s.box}>
        {targets.map((c) => {
          const since = d.completed[c.id];
          const call = actualCalls(verify.data?.items ?? []).find(
            (x) =>
              since &&
              x.created_at_ms >= since &&
              resolveCallClient(x).kind === c.id &&
              (usable.includes(x.model_hash ?? "") || usable.includes(x.routing?.group_id ?? "")),
          );
          return (
            <div className={s.row} key={c.id}>
              <strong>{c.label}</strong>
              <div className={s.main}>
                {report[c.id] ||
                  (!since
                    ? t("尚未配置")
                    : call
                      ? callModelLabel(call) + " · " + (call.status === "completed" ? t("验证成功") : call.status)
                      : t("等待真实调用"))}
              </div>
              <ShortcutLink to={harnessRoutes[c.id]}>{t("检查配置")}</ShortcutLink>
            </div>
          );
        })}
      </div>
      <div className={s.actions}>
        {targets.some((c) => !d.completed[c.id]) && <Button onClick={() => ask(true)}>{t("重试失败项")}</Button>}
        <Button variant="primary" onClick={finish}>
          {t("完成")}
        </Button>
        <Button onClick={() => nav("/")}>{t("稍后继续")}</Button>
      </div>
    </div>
  );
  const detail = d.mode === "step" && d.detail;
  return (
    <>
      <PageActions>
        <Button variant="link" disabled={busy} onClick={() => nav("/")}>
          {t("稍后继续")}
        </Button>
        <Button disabled={busy} onClick={finish}>
          {t("跳过引导")}
        </Button>
      </PageActions>
      <PageContent
        title={d.step ? t("配置引导") : t("欢迎使用 CR BYOK")}
        sections={[
          {
            key: "setup",
            estimatedHeight: 650,
            content: (
              <fieldset disabled={busy} style={{ border: 0, padding: 0, minWidth: 0, margin: 0 }}>
                <div className={s.stack}>
                  {d.step === 4 ? (
                    verification
                  ) : (
                    <>
                      {(!d.step || quick) && guide}
                      {!d.step && <strong>{t("选择引导方式")}</strong>}
                      {modeBar}
                      {d.mode === "step" && (
                        <label>
                          <input
                            type="checkbox"
                            checked={d.detail}
                            onChange={() => patch({ detail: !d.detail })}
                          />
                          {t("详细引导")}
                        </label>
                      )}
                      {d.step > 0 && !quick && (
                        <div className={s.actions}>
                          <Button variant="link" onClick={() => patch({ step: d.step - 1 })}>
                            ‹ {t("返回")}
                          </Button>
                          {names} · {d.step} / 3
                        </div>
                      )}
                      {detail && (
                        <div className={s.sub}>
                          {t("先连接服务，再选可用模型，最后检查将写入的配置。随时可以切换引导方式。")}
                        </div>
                      )}
                      {d.step > 0 && (quick || d.step === 1) && source}
                      {d.step > 0 && (quick || d.step === 2) && select}
                      {d.step > 0 && (quick || d.step === 3) && (
                        <>
                          {preview}
                          {needsCA && (
                            <CursorCaCard
                              status={queries.cursor.data ?? null}
                              onRefresh={async () => {
                                await queries.cursor.refetch();
                              }}
                            />
                          )}
                          {quota.data?.enabled && quota.data.configured_limit_bytes === null && (
                            <div>
                              <Button onClick={() => setAdvanced(true)}>{t("高级设置")}</Button>
                            </div>
                          )}
                        </>
                      )}
                      <div className={s.actions}>
                        {!d.step ? (
                          <Button variant="primary" disabled={!targets.length} onClick={begin}>
                            {t("开始配置")}
                          </Button>
                        ) : quick || d.step === 3 ? (
                          <Button
                            variant="primary"
                            disabled={!canApply || needsCA || d.source === "key"}
                            onClick={() => ask(true)}
                          >
                            {t("确认并应用")}
                          </Button>
                        ) : (
                          <Button
                            variant="primary"
                            disabled={d.step === 1 ? d.source === "key" || !options.length : !usable.length}
                            onClick={() => patch({ step: d.step + 1 })}
                          >
                            {t("下一步")}
                          </Button>
                        )}
                      </div>
                    </>
                  )}
                  {error && (
                    <span role="alert" className={s.warn}>
                      {error}
                    </span>
                  )}
                </div>
              </fieldset>
            ),
          },
        ]}
      />
      {advanced && (
        <InitialSettings
          visibleClients={d.clients}
          onClose={() => setAdvanced(false)}
          onConfirmed={() => setAdvanced(false)}
        />
      )}
      <Modal open={confirm} title={t("确认接管")} onClose={() => ask(false)} onSubmit={() => void errors(apply)}>
        {preview}
      </Modal>
      {testing && (
        <Modal
          open
          title={t("测试模型")}
          onClose={() => test(null)}
          submitDisabled={!testing.length || !!tests.testingIds.size}
          onSubmit={() =>
            void tests.testModelsBatch(
              items.filter((m) => testing.includes(m.id)).map((m) => ({ id: m.id, display_name: m.name })),
            )
          }
          submitLabel={t("确认测试")}
        >
          <p>{t("测试将调用所选模型，可能产生费用。")}</p>
          <ModelSelect
            searchable
            mode="multiple"
            label={t("测试模型")}
            value={testing}
            options={options.filter((o) => items.some((m) => m.id === o.value))}
            onChange={test}
          />
          {testing.map((id) => (
            <div className={s.row} key={id}>
              {options.find((o) => o.value === id)?.label} · {tests.testResults.get(id)?.status ?? "—"}
            </div>
          ))}
          {tests.testingIds.size > 0 ? (
            <Button onClick={() => void tests.cancelModelsBatch(testing)}>{t("停止测试")}</Button>
          ) : (
            <Button
              disabled={!testing.some((id) => tests.testResults.get(id)?.status === "success")}
              onClick={() => {
                patch({
                  selected: [
                    ...new Set([
                      ...usable,
                      ...testing.filter((id) => tests.testResults.get(id)?.status === "success"),
                    ]),
                  ],
                });
                test(null);
              }}
            >
              {t("选中全部可用模型")}
            </Button>
          )}
        </Modal>
      )}
    </>
  );
}
