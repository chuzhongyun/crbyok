import { record, safeGroup } from "../history/journal";
import { readLocal, writeLocal } from "../../app/experience";
import { useConnection, usePageData } from "../../shell/ConnectionProvider";
import { DraftLeaveDialog, useDraftGuard } from "../../routes/useDestination";
import { useLocation, useSearchParams } from "react-router-dom";
import { useEffect, useRef, useState } from "react";
import { useQueries, useQueryClient } from "@tanstack/react-query";
import { controlApi, copyTextToClipboard } from "../../api/client";
import type { RouteEntry, RoutingGroup, RoutingRow } from "../../api/generated";
import { topicKey } from "../../api/keys";
import { usePlugins } from "../../api/plugins";
import { useModelCatalog } from "../../api/models";
import { useRoutingGroups } from "../../api/routingGroups";
import { useApiScope } from "../../app/ApiScope";
import { useI18n } from "../../i18n/store";
import { PageActions } from "../../shell/PageActions";
import { RoutePlaceholder } from "../../shell/RoutePlaceholder";
import { PageContent } from "../../shell/layout/PageContent";
import { Button } from "../../ui/Button";
import { ActionMenu } from "../../ui/ActionMenu";
import { Card } from "../../ui/Card";
import { Checkbox } from "../../ui/Checkbox";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import { TextInput } from "../../ui/FormControls";
import { Modal } from "../../ui/Modal";
import { useMessage } from "../../ui/message";
import {
  retainApprovals,
  draftGroup,
  entryLabels,
  matchesPattern,
  previewInput,
  reasonLabel,
  selectMembers,
  routeResult,
  withMembers,
  suggestions,
  sharedModel,
} from "./routing";
import { accountLabel, choices } from "./catalog";
import { GroupCard, type Operation } from "./GroupCard";
import { GroupEditor } from "./GroupEditor";
import { Inspector } from "./Inspector";
import { duplicate, readRecipe, recipe, suggest } from "./sharing";
import s from "./RoutingGroupsPage.module.scss";

type Review = { group: RoutingGroup; rows: RoutingRow[]; accepted: string[] };
type Dialog = {
  kind: "delete" | "test" | "reset" | "history" | "recent" | "share";
  group: RoutingGroup;
  member?: string;
};
type Tool = "import" | "smart" | "templates";
const entries = () => Object.keys(entryLabels()) as RouteEntry[];

export default function RoutingGroupsPage() {
  const query = useRoutingGroups();
  usePageData("routing-groups", !!query.data);
  const scope = useApiScope();
  const client = useQueryClient();
  const { models, isPending: loadingModels } = useModelCatalog();
  const { data: plugins = [], isPending: loadingPlugins } = usePlugins();
  const { locale } = useI18n();
  const message = useMessage();
  const { state } = useLocation();
  const [params, setParams] = useSearchParams();
  const [draft, setDraft] = useState<RoutingGroup>();
  const [original, setOriginal] = useState<RoutingGroup>();
  const [pending, setPending] = useState<{ run: () => void }>();
  const [review, setReview] = useState<Review>();
  const [dialog, setDialog] = useState<Dialog>();
  const [tool, setTool] = useState<Tool>();
  const [text, setText] = useState("");
  const [search, setSearch] = useState("");
  const [busy, setBusy] = useState(false);
  const ignoredKey = "routing-groups:ignored:" + JSON.stringify(scope);
  const [ignored, setIgnored] = useState<string[]>(() => {
    try {
      return JSON.parse(localStorage.getItem(ignoredKey) ?? "[]");
    } catch {
      return [];
    }
  });
  const groups = [...(query.data?.items ?? [])].sort(
    (a, b) =>
      Number(!!b.policy?.pinned) - Number(!!a.policy?.pinned) ||
      (a.policy?.position ?? 0) - (b.policy?.position ?? 0),
  );
  const taken = [...groups, ...(query.data?.reserved_slugs ?? []).map((slug) => ({ slug }))];
  const target = params.get("group");
  const isNew = params.has("new");
  const inspected = target ? groups.filter((g) => g.id === target) : isNew ? [] : groups;
  const reports = useQueries({
    queries: inspected.map((g) => ({
      queryKey: [...topicKey(scope, "models"), "route-health", g.id, g.revision],
      queryFn: ({ signal }: { signal: AbortSignal }) => controlApi.routingGroupsHealth(g.id!, { signal }),
      refetchInterval: dialog?.kind === "recent" && g.id === dialog.group.id ? 1500 : 30000,
    })),
  });
  const report = (g: RoutingGroup) => reports[inspected.findIndex((v) => v.id === g.id)]?.data;
  const options = choices(models, plugins, locale);
  const joining = params.get("join");
  const targetTab = params.get("tab");
  const loaded = useRef<string | null>(null);
  const dirty = !!draft && JSON.stringify(original) !== JSON.stringify(draft);
  const connected = useConnection().kind === "ready";
  type Saved = { scope: string; group: RoutingGroup; base?: RoutingGroup };
  const [savedDrafts, setSavedDrafts] = useState(() => readLocal<Record<string, Saved>>("group-drafts", {}));
  function saveLocal(id: string, value?: Saved) {
    const drafts = readLocal<Record<string, Saved>>("group-drafts", {});
    if (value) drafts[id] = value;
    else delete drafts[id];
    if (!writeLocal("group-drafts", drafts)) message(t("无法保存草稿"));
    else setSavedDrafts(drafts);
  }
  useEffect(() => {
    if (dirty && draft)
      saveLocal(draft.id ?? "new", { scope, group: safeGroup(draft), base: original && safeGroup(original) });
  }, [dirty, draft, original, scope]);
  const release = useDraftGuard(
    dirty,
    "object",
    savedDrafts[draft?.id ?? "new"] ? () => saveLocal(draft?.id ?? "new") : undefined,
  );
  const releaseBusy = useDraftGuard(busy, "busy");
  const changeTarget = (fields: Record<string, string>, replace = false) => {
    const next = new URLSearchParams(params);
    for (const key of ["group", "tab", "focus", "model", "join", "new"]) next.delete(key);
    for (const [key, value] of Object.entries(fields)) next.set(key, value);
    setParams(next, { replace: replace || !!state?.from, state });
  };
  useEffect(() => {
    if (!query.data) return;
    const id = params.get("model");
    if (id) {
      if (loadingModels || loadingPlugins) return;
      const choice = options.find((o) => o.value === id);
      const base = groups.find((g) => g.id === target);
      changeTarget(target ? { group: target } : choice ? { new: "1" } : {}, true);
      if (!choice || (target && !base)) {
        message(t("模型已不可用"));
        return;
      }
      loaded.current = target;
      setOriginal(base);
      setDraft(
        base
          ? { ...base, members: selectMembers(base, [...base.members.map((m) => m.model_id), id]) }
          : draftGroup(choice.model, taken, [id]),
      );
      setSearch("");
      return;
    }
    if (isNew && !draft) {
      changeTarget({}, true);
      return;
    }
    if (target !== loaded.current || (!target && !isNew && draft && !original)) {
      loaded.current = target;
      const g = groups.find((item) => item.id === target);
      setOriginal(g);
      setDraft(g);
      setSearch("");
      setDialog(undefined);
      if (target && !g) message(t("路由组已不可用"));
    }
    if (targetTab === "recent" || targetTab === "history") {
      const g = groups.find((item) => item.id === target);
      if (g) setDialog({ kind: targetTab, group: g });
      changeTarget(target ? { group: target } : {}, true);
    }
  }, [target, targetTab, params, query.data, loadingModels, loadingPlugins]);
  const labels = entryLabels();
  const showTool = (name: Tool) => {
    setText("");
    setTool(name);
  };
  const close = () => {
    release();
    releaseBusy();
    loaded.current = null;
    if (target || targetTab || joining || isNew) changeTarget({}, true);
    setDraft(undefined);
    setOriginal(undefined);
  };
  const guard = (run: () => void) => {
    if (dirty) setPending({ run });
    else run();
  };
  const edit = (g: RoutingGroup, base?: RoutingGroup) => {
    loaded.current = base?.id ?? null;
    if (target !== loaded.current || targetTab || isNew !== !base) {
      release();
      changeTarget(base?.id ? { group: base.id } : { new: "1" });
    }
    setOriginal(base);
    setDraft(g);
  };
  const create = (g: RoutingGroup) => guard(() => edit(g));
  const refresh = () => client.invalidateQueries({ queryKey: topicKey(scope, "models") });
  const perform = async (run: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    try {
      await run();
      await refresh();
    } catch (e) {
      message(e instanceof Error ? e.message : String(e), { duration: 6500 });
    } finally {
      setBusy(false);
    }
  };
  const persist = async (g: RoutingGroup) => {
    if (g.id) {
      const before = groups.find((item) => item.id === g.id);
      const updated = await controlApi.routingGroupsUpdate(g.id, g.revision!, g);
      if (before)
        void record(g.name + " · " + t("编辑路由组"), {
          kind: "group",
          before: safeGroup(before),
          after: safeGroup(updated),
        });
    } else {
      await controlApi.routingGroupsCreate({ ...g, policy: { ...g.policy, position: Date.now() } });
      void record(g.name + " · " + t("新建路由组"));
    }
    setReview(undefined);
    if (draft && g.id === draft.id) {
      saveLocal(draft.id ?? "new");
      close();
    }
    message(t("路由组已保存"));
  };
  const save = (input: RoutingGroup) =>
    void perform(async () => {
      const prev = groups.find((p) => p.id === input.id);
      const g = retainApprovals(input, prev);
      if (!g.enabled) {
        await persist(g);
        return;
      }
      const rows = (await controlApi.routingGroupsPreview(previewInput(g))).rows;
      const reviewRows = rows.filter((r) => g.members.some((m) => m.model_id === r.model_id && m.enabled));
      if (
        !reviewRows.some((r) => {
          const m = g.members.find((m) => m.model_id === r.model_id)!;
          return !m.destination || r.destination !== m.destination;
        })
      ) {
        await persist(g);
        return;
      }
      setReview({
        group: g,
        rows: reviewRows,
        accepted: reviewRows.filter((r) => r.destination && r.reason !== "linked").map((r) => r.model_id),
      });
    });
  const confirm = (r: Review, enabled: boolean) =>
    void perform(async () => {
      const previous = groups.find((g) => g.id === r.group.id);
      const members = retainApprovals(r.group, previous).members.map((m) => {
        const row = r.rows.find((v) => v.model_id === m.model_id);
        if (!row) return m;
        if (!enabled) return m;
        return r.accepted.includes(m.model_id)
          ? { ...m, destination: row.destination }
          : { ...m, enabled: false, destination: "" };
      });
      await persist(withMembers({ ...r.group, enabled }, members));
    });
  const allowedEntries = (group: RoutingGroup, id: string) => {
    const source = group.members.find((m) => m.model_id === id)?.options?.source_group;
    const child = source ? groups.find((v) => v.id === source) : undefined;
    return (options.find((o) => o.value === id)?.entries ?? []).filter(
      (e) => !source || child?.entries.includes(e),
    );
  };
  const supported = (group: RoutingGroup, id: string) =>
    allowedEntries(group, id).some((e) => group.entries.includes(e));
  const execute = (d: Dialog) =>
    void perform(async () => {
      const g = d.group;
      if (d.kind === "delete") {
        await controlApi.routingGroupsDelete(g.id!, g.revision!);
        saveLocal(g.id!);
        void record(g.name + " · " + t("删除路由组"), { kind: "deleted-group", value: safeGroup(g) });
      }
      if (d.kind === "reset") {
        await controlApi.routingGroupsReset(g.id!);
        message(t("会话偏好已重置"));
      }
      if (d.kind === "test") {
        const selected = options.find((o) => o.value === d.member);
        const entry = g.entries.find((e) => !selected || selected.entries.includes(e));
        if (!entry) throw Error(t("模型未授权给此组的客户端"));
        const trace = await controlApi.routingGroupsTest(g.id!, {
          ...previewInput(g, entry),
          test_member: d.member,
        });
        message(routeResult(trace), { duration: 7000 });
      }
      setDialog(undefined);
    });
  const act = (g: RoutingGroup, op: Operation) => {
    if (op === "edit") guard(() => edit(g, g));
    else if (op === "duplicate") create(duplicate(g, taken));
    else if (op === "smart")
      guard(() => {
        edit(g, g);
        showTool("smart");
      });
    else setDialog({ kind: op, group: g });
  };
  const move = (id: string, to: number) => {
    const from = groups.findIndex((g) => g.id === id);
    if (
      from < 0 ||
      from === to ||
      to < 0 ||
      to >= groups.length ||
      !!groups[from].policy?.pinned !== !!groups[to].policy?.pinned
    )
      return;
    const list = [...groups];
    list.splice(to, 0, ...list.splice(from, 1));
    const lo = list[to - 1]?.policy?.position ?? 0,
      hi = list[to + 1]?.policy?.position ?? lo + 2000;
    if (hi - lo > 1) save({ ...list[to], policy: { ...list[to].policy, position: Math.floor((lo + hi) / 2) } });
    else
      void perform(async () => {
        try {
          for (const [i, g] of list.entries())
            await controlApi.routingGroupsUpdate(g.id!, g.revision!, {
              ...g,
              policy: { ...g.policy, position: 1000 * (i + 1) },
            });
        } finally {
          await refresh();
        }
      });
  };
  const toggleIgnored = (items: string[]) => {
    setIgnored(items);
    localStorage.setItem(ignoredKey, JSON.stringify(items));
  };
  const discovered = suggestions(
    options.map((o) => ({ id: o.value, model: o.model, provider: o.provider })),
    groups,
  ).filter((list) => !ignored.includes(list[0].model));
  const proposed = discovered.filter((list) => !groups.some((group) => sharedModel(group, list)));
  const additions = groups
    .map((g) => ({
      g,
      extra: options.filter(
        (o) =>
          !g.members.some((m) => m.model_id === o.value) &&
          (matchesPattern(o.model, g.policy?.pattern ?? "") ||
            discovered.some((list) => sharedModel(g, list) && list.some((v) => v.id === o.value))),
      ),
    }))
    .filter((v) => v.extra.length);
  const filtered = groups.filter(
    (g) =>
      g.id === draft?.id ||
      [
        g.name,
        g.slug,
        g.policy?.note,
        ...g.members.map((m) => {
          const option = options.find((o) => o.value === m.model_id);
          return [option?.label, option?.group, m.model_id].join(" ");
        }),
      ]
        .join(" ")
        .toLowerCase()
        .includes(search.trim().toLowerCase()),
  );
  const editor = draft && (
    <GroupEditor
      key={draft.id ?? "new"}
      group={draft}
      original={original}
      groups={groups}
      taken={taken}
      busy={busy}
      dirty={dirty}
      options={options}
      inspectDisabled={busy || dirty}
      inspect={(kind) => {
        if (original) setDialog({ kind, group: original });
      }}
      update={setDraft}
      save={(g) => (connected ? save(g) : message(t("草稿已保留，重新连接后请核对并保存")))}
      close={() => guard(close)}
      smart={() => showTool("smart")}
      health={report(draft)}
      test={(member) => setDialog({ kind: "test", group: draft, member })}
    />
  );
  if (!query.data) return <RoutePlaceholder retry={query.isError ? () => void query.refetch() : undefined} />;
  const blocks = [
    ...(!draft
      ? Object.entries(savedDrafts).map(([id, v]) => {
          const current = groups.find((g) => g.id === v.group.id);
          const match = v.scope === scope && current?.revision === v.base?.revision;
          return {
            key: "draft-" + id,
            estimatedHeight: 64,
            content: (
              <div className={s.line}>
                <strong>{v.group.name || t("新建组")}</strong>
                <span className={s.note}>
                  {match ? t("有未保存修改") : t("来源或版本已变化，可另存为新组，请重新核对成员")}
                </span>
                <Button
                  onClick={() => {
                    if (match)
                      edit({ ...v.group, policy: { ...v.group.policy, note: current?.policy?.note } }, current);
                    else
                      create({
                        ...v.group,
                        id: undefined,
                        revision: undefined,
                        slug: "",
                        enabled: false,
                        members: [],
                        manual_target: null,
                      });
                  }}
                >
                  {match ? t("继续编辑") : t("复制为新组")}
                </Button>
                <Button onClick={() => saveLocal(id)}>{t("丢弃草稿")}</Button>
              </div>
            ),
          };
        })
      : []),
    {
      key: "bar",
      estimatedHeight: 45,
      content: (
        <div className={s.line}>
          <span className={s.note}>
            {t("{total} 个组 · {active} 个已开启", {
              total: groups.length,
              active: groups.filter((g) => g.enabled).length,
            })}
          </span>
          <span className={s.grow} />
          <div className={s.search}>
            <TextInput
              type="search"
              value={search}
              placeholder={t("搜索组或模型")}
              aria-label={t("搜索组或模型")}
              onChange={(e) => setSearch(e.target.value)}
            />
          </div>
        </div>
      ),
    },
    ...filtered.map((g) => ({
      key: g.id!,
      estimatedHeight: 130,
      content: (
        <GroupCard
          group={g}
          health={report(g)}
          busy={busy || !!draft}
          options={options}
          act={(op) => act(g, op)}
          save={save}
          move={(id, direction) => move(id, groups.indexOf(g) + direction)}
          drop={(id) => move(id, groups.indexOf(g))}
        />
      ),
    })),
    ...(!draft && !filtered.length
      ? [
          {
            key: "empty",
            estimatedHeight: 115,
            content: (
              <Card className={s.empty}>
                <strong>{search ? t("没有匹配的路由组") : t("把多个模型作为一个模型使用")}</strong>
                {!search && <span>{t("从不同供应商选择模型，遇到限流或故障时自动切换。")}</span>}
              </Card>
            ),
          },
        ]
      : []),
    ...(!draft && !search && (proposed.length || ignored.length || additions.length)
      ? [
          {
            key: "suggest",
            estimatedHeight: 130,
            content: (
              <details className={s.discovery} open={!groups.length}>
                <summary>
                  {t("自动发现")} · {proposed.length + additions.length}
                </summary>
                {additions.map(({ g, extra }) => (
                  <Card key={g.id} className={s.row}>
                    <div className={s.summary}>
                      <strong>{g.name}</strong>
                      <span>{extra.map((o) => o.label + " · " + o.group).join(" · ")}</span>
                    </div>
                    <Button
                      size="small"
                      onClick={() =>
                        edit(
                          {
                            ...g,
                            members: selectMembers(g, [
                              ...g.members.map((m) => m.model_id),
                              ...extra.map((o) => o.value),
                            ]),
                          },
                          g,
                        )
                      }
                    >
                      {t("查看新匹配")}
                    </Button>
                  </Card>
                ))}
                {proposed.map((list) => {
                  const name = list[0].model,
                    ids = list.map((m) => m.id),
                    g = draftGroup(name, taken, ids);
                  return (
                    <Card className={s.row} key={name}>
                      <div className={s.summary}>
                        <strong>{name}</strong>
                        <span>{ids.map((id) => options.find((o) => o.value === id)?.group).join(" → ")}</span>
                      </div>
                      <Button
                        size="small"
                        variant="ghost"
                        disabled={busy}
                        onClick={() => toggleIgnored([...ignored, name])}
                      >
                        {t("忽略")}
                      </Button>
                      <Button size="small" disabled={busy} onClick={() => create(g)}>
                        {t("编辑")}
                      </Button>
                      <Button size="small" disabled={busy} onClick={() => save(g)}>
                        {t("启用")}
                      </Button>
                    </Card>
                  );
                })}
                {!!ignored.length && (
                  <Button variant="link" onClick={() => toggleIgnored([])}>
                    {t("恢复已忽略的建议")}
                  </Button>
                )}
              </details>
            ),
          },
        ]
      : []),
  ];
  return (
    <>
      {joining && (
        <Modal open title={t("加入路由组")} onClose={() => changeTarget({}, true)}>
          <div className={s.stack}>
            <Button onClick={() => changeTarget({ model: joining }, true)}>{t("新建路由组")}</Button>
            {groups.map((g) => (
              <Button
                key={g.id}
                disabled={g.members.some((m) => m.model_id === joining)}
                onClick={() => changeTarget({ model: joining, group: g.id! }, true)}
              >
                {g.name}
              </Button>
            ))}
          </div>
        </Modal>
      )}
      {!draft && (
        <PageActions>
          <ActionMenu
            label={t("更多")}
            disabled={busy}
            items={[
              {
                id: "smart",
                label: t("智能创建"),
                onSelect: () =>
                  guard(() => {
                    close();
                    showTool("smart");
                  }),
              },
              { id: "templates", label: t("组模板"), onSelect: () => showTool("templates") },
              { id: "import", label: t("导入"), onSelect: () => showTool("import") },
            ]}
          />
          <Button variant="primary" disabled={busy} onClick={() => create(draftGroup("", taken))}>
            ＋ {t("新建组")}
          </Button>
        </PageActions>
      )}
      <PageContent title={t("路由组")} sections={blocks} scrollKey="groups" />
      {editor && (
        <Modal open side customFooter title={draft?.name || t("新建组")} onClose={() => guard(close)} busy={busy}>
          {editor}
        </Modal>
      )}
      {pending && (
        <DraftLeaveDialog
          cancel={() => setPending(undefined)}
          keep={() => {
            setPending(undefined);
            pending.run();
          }}
          discard={() => {
            setPending(undefined);
            if (draft) saveLocal(draft.id ?? "new");
            pending.run();
          }}
        />
      )}
      {review && (
        <Modal
          open
          wide
          title={t("确认使用范围")}
          busy={busy}
          submitLabel={t("确认并启用")}
          submitDisabled={
            !review.group.entries.length ||
            review.accepted.some((id) => !supported(review.group, id)) ||
            !review.group.members.some(
              (m) =>
                m.enabled &&
                (!review.rows.some((r) => r.model_id === m.model_id) || review.accepted.includes(m.model_id)),
            ) ||
            (review.group.strategy === "manual" &&
              review.rows.some(
                (r) => r.model_id === review.group.manual_target && !review.accepted.includes(r.model_id),
              ))
          }
          secondaryAction={
            <Button disabled={busy} onClick={() => confirm(review, false)}>
              {t("保存为关闭的组")}
            </Button>
          }
          onClose={() => setReview(undefined)}
          onSubmit={() => confirm(review, true)}
        >
          <div className={s.stack}>
            <strong>
              {review.group.name} · group/{review.group.slug}
            </strong>
            <div className={s.line}>
              {entries().map((e) => (
                <Checkbox
                  key={e}
                  label={labels[e]}
                  checked={review.group.entries.includes(e)}
                  onChange={(on) => {
                    const g = review.group;
                    setReview({
                      ...review,
                      group: { ...g, entries: on ? [...g.entries, e] : g.entries.filter((x) => x !== e) },
                    });
                  }}
                />
              ))}
            </div>
            <span>{t("勾选的供应商可以接收对话、工具参数和结果。未勾选的成员将停用。")}</span>
            {review.rows.map((r) => (
              <div key={r.model_id} className={s.stack}>
                <Checkbox
                  label={r.label}
                  checked={review.accepted.includes(r.model_id)}
                  disabled={!r.destination || r.reason === "linked"}
                  onChange={(on) =>
                    setReview({
                      ...review,
                      accepted: on
                        ? [...review.accepted, r.model_id]
                        : review.accepted.filter((id) => id !== r.model_id),
                    })
                  }
                />
                <span className={s.note}>
                  {!supported(review.group, r.model_id) && (
                    <span className={s.warning}>
                      {t("未授权此入口")} ·{" "}
                      {allowedEntries(review.group, r.model_id)
                        .map((e) => labels[e])
                        .join(" / ")}
                      <br />
                    </span>
                  )}
                  {[r.host || reasonLabel(r.reason), accountLabel(options, review.group, r.model_id)]
                    .filter(Boolean)
                    .join(" · ")}
                </span>
              </div>
            ))}
          </div>
        </Modal>
      )}
      {dialog &&
        (dialog.kind === "recent" || dialog.kind === "history" ? (
          <Inspector
            group={dialog.group}
            options={options}
            health={report(dialog.group)}
            history={dialog.kind === "history"}
            close={() => setDialog(undefined)}
            restore={(v) => {
              setDialog(undefined);
              guard(() => edit(v, dialog.group));
            }}
          />
        ) : dialog.kind === "share" ? (
          <Modal
            open
            title={t("分享配置")}
            submitLabel={t("复制")}
            onClose={() => setDialog(undefined)}
            onSubmit={() =>
              void copyTextToClipboard(recipe(dialog.group, options))
                .then(() => {
                  message(t("已复制"));
                  setDialog(undefined);
                })
                .catch((e) => message(String(e)))
            }
          >
            <div className={s.stack}>
              <span>{t("仅分享名称、模型、策略和规则。不会包含账号、授权或对话。")}</span>
              <textarea className={s.textarea} readOnly value={recipe(dialog.group, options)} />
            </div>
          </Modal>
        ) : (
          <ConfirmDialog
            open
            busy={busy}
            title={
              dialog.kind === "delete"
                ? t("删除路由组？")
                : dialog.kind === "reset"
                  ? t("重置会话偏好？")
                  : dialog.member
                    ? t("测试此模型")
                    : t("测试整组")
            }
            onCancel={() => setDialog(undefined)}
            onConfirm={() => execute(dialog)}
          >
            {dialog.group.name} ·{" "}
            {dialog.kind === "delete"
              ? t("删除后，客户端将无法再使用此组。")
              : dialog.kind === "reset"
                ? t("正在执行的回合不受影响。")
                : t("将发送真实请求，可能消耗账号额度。")}
          </ConfirmDialog>
        ))}
      {tool && (
        <Modal
          open
          title={
            tool === "templates"
              ? t("组模板")
              : tool === "import"
                ? t("导入")
                : draft
                  ? t("智能编辑")
                  : t("智能创建")
          }
          onClose={() => setTool(undefined)}
          submitDisabled={!text.trim()}
          submitLabel={t("预览草稿")}
          onSubmit={
            tool === "templates"
              ? undefined
              : () => {
                  try {
                    if (tool === "smart") {
                      const next = suggest(text, options, taken, draft);
                      if (draft) setDraft(next);
                      else create(next);
                    } else {
                      const result = readRecipe(text, options, taken);
                      if (result.missing.length)
                        message(
                          t("以下模型未匹配，请在草稿中补充：{models}", { models: result.missing.join(" · ") }),
                          { duration: 8000 },
                        );
                      create(result.group);
                    }
                    setTool(undefined);
                  } catch {
                    message(t("无法识别这份路由组配置"));
                  }
                }
          }
        >
          <div className={s.stack}>
            {tool === "templates" ? (
              (
                [
                  ["ordered", t("主用和备用")],
                  ["rotate", t("轮流使用")],
                  ["weighted", t("按权重分配")],
                  ["quota", t("订阅额度优先")],
                ] as const
              ).map(([strategy, name]) => (
                <Button
                  key={strategy}
                  onClick={() => {
                    setTool(undefined);
                    create({
                      ...draftGroup(name, taken),
                      strategy,
                      policy: { affinity: strategy === "rotate" || strategy === "weighted" ? "turn" : "auto" },
                    });
                  }}
                >
                  {name}
                </Button>
              ))
            ) : (
              <>
                <span className={s.note}>
                  {tool === "smart"
                    ? t("在本机按模型名、供应商和策略关键词匹配，例如 GPT-5 按权重。仅生成草稿。")
                    : t("粘贴分享配置，导入后默认关闭。")}
                </span>
                <textarea
                  autoFocus
                  maxLength={100000}
                  className={s.textarea}
                  value={text}
                  onChange={(e) => setText(e.target.value)}
                />
              </>
            )}
          </div>
        </Modal>
      )}
    </>
  );
}
