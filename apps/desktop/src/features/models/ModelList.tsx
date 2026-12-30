import { isPluginEnabled } from "../../shared/utils/modelProvider";
import { usePageData } from "../../shell/ConnectionProvider";
import { useEffect, useState } from "react";
import { useExperience, configure, toggle } from "../../app/experience";
import { useModelAccess } from "./access";
import { Switch } from "../../ui/Switch";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import { useLocation, useSearchParams } from "react-router-dom";
import { useProviderCatalog, useUpdateProviderModel } from "../../api/providers";
import { usePlugins, useRefreshPlugin } from "../../api/plugins";
import { useRoutingGroups } from "../../api/routingGroups";
import { controlApi } from "../../api/client";
import { useHarnessClientList } from "../../shared/harnessClients";
import { useDestination, useReturnState } from "../../routes/useDestination";
import { destination, groupPage, providerPage, pluginPage } from "../../routes/destinations";
import { ProviderIcon } from "../../ui/ProviderIcon";
import { Icon } from "../../ui/Icon";
import { navRoutingIcon } from "../../ui/icons";
import { VirtualList } from "../../ui/VirtualList";
import { Select } from "../../ui/Select";
import { Button } from "../../ui/Button";
import { Modal } from "../../ui/Modal";
import { useMessage } from "../../ui/message";
import { TextInput } from "../../ui/FormControls";
import { ModelSettingsModal } from "./ModelSettingsModal";
import { modelRows, type ModelRow } from "./catalog";
import { useModelTests } from "./useModelTests";
import { ModelTestResult } from "./ModelTestResult";
import s from "./Models.module.scss";

export function ModelList({ cursor = false }: { cursor?: boolean }) {
  const providers = useProviderCatalog(),
    plugins = usePlugins(),
    groups = useRoutingGroups();
  usePageData("models", !!providers.data && !cursor);
  const clients = useHarnessClientList();
  const { state } = useLocation();
  const [params, setParams] = useSearchParams();
  const client = clients.find((c) => c.id === (cursor ? "cursor" : params.get("client")));
  const [text, setText] = useReturnState("modelText", "");
  const go = useDestination();
  const [source, setSource] = useReturnState("modelSource", "");
  const purpose = params.get("purpose") ?? "",
    status = params.get("status") ?? "";
  const tests = useModelTests();
  const access = useModelAccess(client?.id, providers.revision);
  const { layout } = useExperience();
  const [width, setWidth] = useState(innerWidth);
  useEffect(() => {
    const resize = () => setWidth(innerWidth);
    window.addEventListener("resize", resize);
    return () => window.removeEventListener("resize", resize);
  }, []);
  const [collapsed, collapse] = useState<string[]>([]);
  const [stopping, stop] = useState<ModelRow>();
  const raw = modelRows(providers.providers, plugins.data ?? [], groups.data?.items ?? [], client?.id);
  if (client)
    for (const m of raw) {
      const explicit = access.shown(m);
      if (explicit && m.hiddenByGroup) m.issue = "";
      if (explicit === false && !m.issue) m.issue = t("仅隐藏");
    }
  const query = text.trim().toLowerCase();
  const rows = raw.filter(
    (m) =>
      (!purpose || (purpose === "image") === m.image) &&
      (!status || (status === "open") === !m.issue) &&
      [m.name, m.source, m.upstream].some((v) => v.toLowerCase().includes(query)),
  );
  type Entry = ModelRow | { group: string; name: string; issue: string; count: number };
  const routes: Entry[] = [];
  if (!purpose)
    for (const g of groups.data?.items ?? []) {
      const issue = !g.enabled
        ? t("已关闭")
        : client && !g.entries.includes(client.id)
          ? t("未授权此入口")
          : !g.members.some((m) => m.enabled)
            ? t("无可用成员")
            : "";
      if (
        g.id &&
        (!status || (status === "open") === !issue) &&
        [g.name, g.slug].some((v) => v.toLowerCase().includes(query))
      )
        routes.push({ group: g.id, name: g.name, issue, count: g.members.length });
    }
  const selected = raw.find((m) => m.id === params.get("model"));
  const bySource = new Map<string, ModelRow[]>();
  for (const row of rows) {
    const bucket = bySource.get(row.origin);
    if (bucket) bucket.push(row);
    else bySource.set(row.origin, [row]);
  }
  const sources = Array.from(bySource, ([key, models]) => {
    const first = models[0];
    return {
      key,
      label: first.source,
      models,
      first,
      disabled: first.provider?.enabled === false,
    };
  }).sort((a, b) => Number(a.disabled) - Number(b.disabled));
  type Section = { key: string; label: string; models: Entry[]; first?: ModelRow; disabled?: boolean };
  const sections: Section[] = [...sources];
  if (routes.length) sections.unshift({ key: "groups", label: t("路由组"), models: routes });
  if (query && sections.length > 1)
    sections.unshift({
      key: "results",
      label: t("全部结果"),
      models: [...routes, ...sources.flatMap((s) => s.models)],
    });
  const current =
    sections.find((b) => b.key === (selected?.origin || source)) ??
    (query ? sections[0] : (sources.find((b) => b.models.some((m) => !m.issue)) ?? sections[0]));
  const count = new Set(raw.map((m) => m.origin)).size;
  const mode =
    layout !== "auto"
      ? layout
      : width < 960 || count <= 3
        ? "groups"
        : count < 7 || width < 1080
          ? "tabs"
          : "directory";
  type Heading = { heading: Section };
  const items: (Entry | Heading)[] =
    mode === "groups"
      ? sections
          .filter((x) => x.key !== "results")
          .flatMap((x) => [{ heading: x }, ...(!query && collapsed.includes(x.key) ? [] : x.models)])
      : (current?.models ?? []);
  const update = (field: string, value: string) => {
    const next = new URLSearchParams(params);
    if (value) next.set(field, value);
    else next.delete(field);
    setParams(next, { replace: true, state });
  };
  const clear = () => {
    setText("");
    setSource("");
    const next = new URLSearchParams(params);
    for (const k of ["purpose", "client", "status", "model"]) next.delete(k);
    setParams(next, { replace: true, state });
  };
  const choose = (label: string, key: string, options: [string, string][], value: string) => {
    return (
      <Select
        ariaLabel={label}
        value={value}
        variant="toolbar"
        options={[["", label], ...options].map(([value, label]) => ({ value, label }))}
        onChange={(v) => {
          setSource("");
          update(key, v);
        }}
      />
    );
  };
  const loading = providers.isPending || plugins.isPending || groups.isPending;
  return (
    <div className={s.list} data-cursor={cursor}>
      <div className={s.filters}>
        <TextInput
          aria-label={t("搜索模型")}
          placeholder={t("搜索模型")}
          value={text}
          onChange={(e) => {
            setText(e.target.value);
            setSource("");
          }}
        />
        {!cursor &&
          choose(
            t("全部客户端"),
            "client",
            clients.map((c) => [c.id, c.label]),
            client?.id ?? "",
          )}
        {choose(
          t("用途"),
          "purpose",
          [
            ["chat", t("对话模型")],
            ["image", t("图片模型")],
          ],
          purpose,
        )}
        {choose(
          t("全部状态"),
          "status",
          [
            ["open", t("只看已开放")],
            ["blocked", t("检查未显示原因")],
          ],
          status,
        )}
        {(text || status || purpose || (!cursor && client)) && (
          <Button variant="link" onClick={clear}>
            {t("清除筛选")}
          </Button>
        )}
        <Select
          variant="toolbar"
          ariaLabel={t("布局")}
          value={layout}
          options={[
            { value: "auto", label: t("自动布局") },
            { value: "groups", label: t("分组列表") },
            { value: "tabs", label: t("顶部分类") },
            { value: "directory", label: t("左侧目录") },
          ]}
          onChange={(v) => configure({ layout: v })}
        />
        {cursor && (
          <Button variant="link" onClick={() => go("/models?client=cursor")}>
            {t("全部模型")}
          </Button>
        )}
      </div>
      {providers.isError || plugins.isError || groups.isError ? (
        <span role="alert">
          {t("加载失败")}{" "}
          <Button
            onClick={() => {
              void providers.refetch();
              void plugins.refetch();
              void groups.refetch();
            }}
          >
            {t("重试")}
          </Button>
        </span>
      ) : null}
      {params.has("model") && !selected && !loading && !providers.isError && !plugins.isError && (
        <span role="alert">
          {t("模型已不可用")} <Button onClick={clear}>{t("返回列表")}</Button>
        </span>
      )}
      {mode === "tabs" && (
        <div className={s.tabs}>
          {sections.map((section) => (
            <button
              type="button"
              key={section.key}
              aria-pressed={current === section}
              onClick={() => setSource(section.key)}
            >
              {section.label} · {section.models.length}
            </button>
          ))}
        </div>
      )}
      <div className={s.directory}>
        {mode === "directory" && current && (
          <div className={s.sources} role="group" aria-label={t("供应商")}>
            <VirtualList
              key={query}
              items={sections}
              itemKey="key"
              estimatedItemHeight={40}
              style={{ height: "100%" }}
              onReady={(api) => api.scrollToIndex(sections.indexOf(current))}
            >
              {(section) => (
                <button
                  type="button"
                  className={s.source}
                  aria-pressed={section === current}
                  title={section.label}
                  onClick={() => setSource(section.key)}
                >
                  {section.first ? (
                    <ProviderIcon
                      name={section.label}
                      size="sm"
                      baseUrl={section.first.provider?.base_url ?? ""}
                      icon={section.first.provider?.icon ?? section.first.plugin?.icon}
                    />
                  ) : section.key === "groups" ? (
                    <Icon icon={navRoutingIcon} />
                  ) : null}
                  <span>
                    {section.label}
                    {section.disabled && <small>{t("已停用")}</small>}
                  </span>
                  <small>{section.models.length}</small>
                </button>
              )}
            </VirtualList>
          </div>
        )}
        <VirtualList
          key={[text, client?.id, status, current?.key, purpose].join("/")}
          className={s.rows}
          items={items}
          onReady={(api) => {
            const index = items.findIndex((r) => !("group" in r) && !("heading" in r) && r.id === selected?.id);
            if (index >= 0) api.scrollToIndex(index, "center");
          }}
          itemKey={(r) =>
            "heading" in r ? "h:" + r.heading.key : "group" in r ? "group:" + r.group : "model:" + r.id
          }
          estimatedItemHeight={48}
          empty={
            <div className={s.empty}>
              {loading ? (
                t("正在加载…")
              ) : (
                <>
                  {" "}
                  {t("没有匹配的结果")}
                  <Button variant="link" onClick={() => go("/providers")}>
                    {t("添加模型")}
                  </Button>
                </>
              )}
            </div>
          }
        >
          {(r) =>
            "heading" in r ? (
              <button
                className={s.groupLabel}
                aria-expanded={!!query || !collapsed.includes(r.heading.key)}
                onClick={() => collapse(toggle(collapsed, r.heading.key))}
              >
                {!query && collapsed.includes(r.heading.key) ? "›" : "⌄"}　{r.heading.label} ·{" "}
                {r.heading.models.length}
              </button>
            ) : (
              <div className={s.modelLine}>
                <button
                  className={s.row}
                  onClick={() => ("group" in r ? go(groupPage(r.group)) : update("model", r.id))}
                >
                  <span>
                    {r.name}
                    {"group" in r ? (
                      <small>
                        {t("路由组")} · {r.count}
                      </small>
                    ) : (
                      <small>
                        {[
                          current?.key === "results" ? r.source : "",
                          r.name.toLowerCase() !== r.upstream.toLowerCase() ? r.upstream : "",
                        ]
                          .filter(Boolean)
                          .join(" · ")}
                      </small>
                    )}
                  </span>
                  <span data-issue={!!r.issue}>
                    {r.issue ||
                      ("group" in r
                        ? t("已启用")
                        : r.image
                          ? t("图片生成")
                          : client
                            ? t("已开放")
                            : r.clients.length === clients.length
                              ? t("全部客户端")
                              : r.clients.map((id) => clients.find((c) => c.id === id)?.label).join(" · "))}
                  </span>
                  <span className={s.edit}>{t("编辑")}</span>
                </button>
                {client &&
                  !("group" in r) &&
                  r.provider?.enabled !== false &&
                  (r.provider?.enabled_clients ?? r.plugin?.enabledClients ?? clients.map((c) => c.id)).includes(
                    client.id,
                  ) && (
                    <div className={s.controls}>
                      <label>
                        {t("使用")}
                        <Switch
                          label={t("使用 {name}", { name: r.name })}
                          disabled={access.busy}
                          checked={r.clients.includes(client.id)}
                          onChange={(value) => (value ? void access.change(r) : stop(r))}
                        />
                      </label>
                      <label>
                        {t("显示")}
                        <Switch
                          label={t("显示 {name}", { name: r.name })}
                          disabled={access.busy || !access.ready || !r.clients.includes(client.id)}
                          checked={r.clients.includes(client.id) && (access.shown(r) ?? !r.hiddenByGroup)}
                          onChange={(v) => void access.change(r, v)}
                        />
                      </label>
                    </div>
                  )}
              </div>
            )
          }
        </VirtualList>
      </div>
      {stopping && (
        <ConfirmDialog
          open
          title={t("停止使用模型？")}
          cancelLabel={t("取消")}
          confirmLabel={t("停止使用")}
          onCancel={() => stop(undefined)}
          onConfirm={() => {
            void access.change(stopping);
            stop(undefined);
          }}
        >
          {client?.label} · {stopping.name}
          <p>{t("已有对话和路由组都将无法使用此模型。只想从列表移除时，请关闭显示。")}</p>
          {stopping.groups.map((g) => g.name).join("、")}
        </ConfirmDialog>
      )}
      {selected && (
        <Edit
          key={selected.id}
          row={selected}
          revision={providers.revision}
          tests={tests}
          close={() => {
            if (!query) setSource(selected.origin);
            update("model", "");
          }}
        />
      )}
    </div>
  );
}

function Edit({
  row: r,
  revision,
  tests,
  close,
}: {
  row: ModelRow;
  revision: string;
  tests: ReturnType<typeof useModelTests>;
  close: () => void;
}) {
  const go = useDestination(),
    message = useMessage();
  const update = useUpdateProviderModel(),
    refresh = useRefreshPlugin();
  const [busy, setBusy] = useState(false);
  const [base] = useState(revision);
  const save = async (work: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await work();
      message(t("模型设置已保存"));
      return true;
    } catch (e) {
      message(String(e));
      return false;
    } finally {
      setBusy(false);
    }
  };
  const common = {
    open: true,
    closeOnSave: true,
    saving: busy,
    onClose: close,
    onTestModel: tests.testModel,
    context: (
      <>
        <div className={s.filters}>
          <Button variant="link" onClick={() => go(r.origin)}>
            {r.source} ›
          </Button>
          {r.issue}
          {r.groups.map((g) => (
            <Button key={g.id} variant="link" onClick={() => go(groupPage(g.id))}>
              {g.name} ›
            </Button>
          ))}
          {!r.image && (
            <Button variant="link" onClick={() => go(destination("/routing-groups", { join: r.id }))}>
              {t("加入路由组")}
            </Button>
          )}
        </div>
        <small>{t("测试将调用所选模型，可能产生费用。")}</small>
        <ModelTestResult state={tests.testResults.get(r.id)} testing={tests.testingIds.has(r.id)} />
      </>
    ),
  };
  if (r.provider) {
    const provider = r.provider;
    return (
      <ModelSettingsModal
        {...common}
        provider={{ ...provider, models: provider.models.filter((m) => m.id === r.id) }}
        onSaveModel={(modelId, input) =>
          save(() => update.mutateAsync({ providerId: provider.id, revision: base, modelId, input }))
        }
      />
    );
  }
  const plugin = r.plugin!,
    channel = r.channel!;
  return (
    <ModelSettingsModal
      {...common}
      plugin={{ ...channel, models: channel.models.filter((m) => m.id === r.id) }}
      clients={plugin.enabledClients}
      onSaveModel={(input: import("../../api/generated").PluginModelEnabledRequest) =>
        save(async () => {
          await controlApi.pluginsSetModelEnabled(plugin.id, channel.id, input);
          await refresh(plugin.id, { includeCatalog: true });
        })
      }
    />
  );
}

export function SourcePicker({ close }: { close: () => void }) {
  const { providers } = useProviderCatalog(),
    { data: plugins } = usePlugins();
  const go = useDestination();
  const sources = [
    { label: t("添加供应商"), path: "/providers?new=1" },
    { label: t("插件市场"), path: "/plugins?tab=marketplace" },
    ...providers.map((p) => ({ label: p.name, path: providerPage(p.id, "models") })),
    ...(plugins ?? []).filter(isPluginEnabled).map((p) => ({ label: p.customName || p.name, path: pluginPage(p.id) })),
  ];
  return (
    <Modal open onClose={close} title={t("选择来源")}>
      <VirtualList items={sources} itemKey="path" style={{ height: "min(42vh," + sources.length * 50 + "px)" }}>
        {(item) => (
          <button className={s.row} onClick={() => go(item.path)}>
            {item.label} ›
          </button>
        )}
      </VirtualList>
    </Modal>
  );
}
