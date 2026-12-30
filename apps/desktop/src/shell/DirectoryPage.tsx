import { useSidebarClients } from "../api/sidebarClients";
import { Select } from "../ui/Select";
import { SegmentedGroup } from "../ui/SegmentedGroup";
import { SettingRow } from "../ui/SettingRow";
import { TextInput } from "../ui/FormControls";
import { addIcon, navModelsIcon, refreshIcon } from "../ui/icons";
import { ConnectedRegion } from "./ConnectedRegion";
import { ShortcutGroup, ShortcutLink } from "./Shortcuts";
import { useSearchParams } from "react-router-dom";
import { directory, homeLabels, metricLabels } from "./directory";
import { useExperience, configure, defaults, move, toggle, pages, metrics } from "../app/experience";
import { canAddSidebarClient, useHarnessClientList, harnessRoutes } from "../shared/harnessClients";
import { PageContent } from "./layout/PageContent";
import { PageActions } from "./PageActions";
import { Button } from "../ui/Button";
import { usePageData } from "./ConnectionProvider";
import s from "./Experience.module.scss";

export function DisplaySettings({ home = false }: { home?: boolean }) {
  const p = useExperience(),
    items = directory();
  function order(field: "home" | "order" | "metric", names: string[], keys: string[], group = p[field]) {
    const hide = field === "order" ? "hidden" : "muted";
    return (
      <div className={s.box}>
        {group.map((key, i) => {
          const index = p[field].indexOf(key),
            label = names[keys.indexOf(key)];
          return (
            <div key={key} className={s.row}>
              <label className={s.main}>
                <input
                  type="checkbox"
                  checked={!p[hide].includes(key)}
                  onChange={() => configure({ [hide]: toggle(p[hide], key) })}
                />
                {label}
              </label>
              {field === "order" && <ShortcutLink to={key}>{t("打开")}</ShortcutLink>}
              <Button
                size="small"
                variant="ghost"
                disabled={!i}
                aria-label={t("上移")}
                onClick={() => configure({ [field]: move(p[field], index, -1) })}
              >
                ↑
              </Button>
              <Button
                size="small"
                variant="ghost"
                disabled={i === group.length - 1}
                aria-label={t("下移")}
                onClick={() => configure({ [field]: move(p[field], index, 1) })}
              >
                ↓
              </Button>
            </div>
          );
        })}
      </div>
    );
  }
  if (home)
    return (
      <div className={s.block}>
        {order("home", homeLabels(), pages)}
        <strong>{t("今日用量")}</strong>
        {order("metric", metricLabels(), metrics)}
        <Button onClick={() => configure({ home: pages, metric: metrics, muted: [] })}>{t("恢复默认")}</Button>
      </div>
    );
  return (
    <div className={s.block}>
      {[
        [0, 2],
        [2, 5],
        [5, 8],
        [8, 10],
      ].map(([a, b]) => (
        <div key={a}>
          {order(
            "order",
            items.map((x) => x.label),
            items.map((x) => x.path),
            p.order.filter((path) => items.slice(a, b).some((x) => x.path === path)),
          )}
        </div>
      ))}
    </div>
  );
}

function AddClientShortcut() {
  const { data } = useSidebarClients();
  if (!data || (!data.pending && !canAddSidebarClient(data.items))) return null;
  return <ShortcutLink to="/setup" icon={addIcon}>{t("添加客户端")}</ShortcutLink>;
}

export default function DirectoryPage() {
  const p = useExperience(),
    [params, setParams] = useSearchParams(),
    tab = params.get("tab") || "nav",
    clients = useHarnessClientList();
  usePageData("directory", true);
  const select = (
    key: "side" | "panel" | "start" | "discover" | "returning" | "cleanup",
    title: string,
    options: string[][],
  ) => (
    <SettingRow
      title={title}
      control={
        <div className={s.control}>
          <Select
            ariaLabel={title}
            value={p[key]}
            options={options.map(([value, label]) => ({ value, label }))}
            onChange={(value) => configure({ [key]: value })}
          />
        </div>
      }
    />
  );
  const number = (key: "prompt" | "keepLog" | "keepTrash" | "keepUndo" | "maxMB", title: string) => (
    <SettingRow
      title={title}
      control={
        <div className={s.control}>
          <TextInput
            aria-label={title}
            type="number"
            min={key === "prompt" || key === "maxMB" ? 1 : 0}
            max={9999}
            value={p[key]}
            onChange={(e) =>
              configure({ [key]: Math.min(9999, Math.max(+e.target.min, e.target.valueAsNumber || 0)) })
            }
          />
        </div>
      }
    />
  );
  const nav = (
    <div className={s.stack}>
      <div className={s.box}>
        {select("side", t("侧边栏"), [
          ["auto", t("自动")],
          ["text", t("文字")],
          ["icons", t("图标")],
          ["hidden", t("收起")],
        ])}
        {select("panel", t("编辑方式"), [
          ["float", t("浮层")],
          ["split", t("并排编辑")],
        ])}
        {select("start", t("启动时打开"), [
          ["auto", t("自动")],
          ["/", t("首页")],
          ["last", t("上次页面")],
          ...directory().map((x) => [x.path, x.label]),
          ...clients.map((c) => [harnessRoutes[c.id], c.label]),
        ])}
      </div>
      <ShortcutGroup>
        {clients.map((c) => (
          <ShortcutLink key={c.id} to={harnessRoutes[c.id]} icon={c.icon}>
            {c.label}
          </ShortcutLink>
        ))}
        <ConnectedRegion><AddClientShortcut /></ConnectedRegion>
      </ShortcutGroup>
      <DisplaySettings />
      <Button onClick={() => configure({ order: defaults.order, hidden: [], side: "auto" })}>
        {t("恢复默认")}
      </Button>
    </div>
  );
  const prefs = (
    <div className={s.stack}>
      <div className={s.box}>
        {number("prompt", t("忽略模型时，第几次询问是否记住"))}
        {select("discover", t("发现新客户端"), [
          ["notice", t("首页提醒")],
          ["setup", t("打开引导")],
          ["silent", t("仅在列表中显示")],
        ])}
        {select("returning", t("模型重新出现"), [
          ["auto", t("恢复原设置")],
          ["ask", t("确认后恢复")],
          ["new", t("当作新模型")],
        ])}
      </div>
      <strong>{t("历史保留天数，0 表示永久")}</strong>
      <div className={s.box}>
        {select("cleanup", t("达到空间上限时"), [
          ["oldest", t("清理最早的普通记录")],
          ["snapshots", t("仅清理撤销快照")],
          ["manual", t("提醒我手动清理")],
        ])}
        {number("keepLog", t("操作历史"))}
        {number("keepTrash", t("回收站"))}
        {number("keepUndo", t("撤销快照"))}
        {number("maxMB", t("历史空间上限（MB）"))}
      </div>
      <ShortcutGroup>
        <ShortcutLink to="/discovery" icon={navModelsIcon}>{t("新模型")}</ShortcutLink>
        <ShortcutLink to="/setup" icon={refreshIcon}>{t("重新运行配置引导")}</ShortcutLink>
      </ShortcutGroup>
    </div>
  );
  return (
    <>
      <PageActions>
        <SegmentedGroup ariaLabel={t("个性化")}>
          {[
            ["nav", t("导航")],
            ["home", t("首页")],
            ["preferences", t("操作偏好")],
          ].map(([id, label]) => (
            <button key={id} type="button" aria-pressed={tab === id} onClick={() => setParams({ tab: id })}>
              {label}
            </button>
          ))}
        </SegmentedGroup>
      </PageActions>
      <PageContent
        scrollKey={tab}
        title={t("个性化")}
        sections={[
          {
            key: tab,
            estimatedHeight: 750,
            content: tab === "preferences" ? prefs : tab === "home" ? <DisplaySettings home /> : nav,
          },
        ]}
      />
    </>
  );
}
