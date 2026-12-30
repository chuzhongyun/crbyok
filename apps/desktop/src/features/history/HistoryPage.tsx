import { Select } from "../../ui/Select";
import { ShortcutLink } from "../../shell/Shortcuts";
import { useEffect, useState } from "react";
import { Link, useLocation } from "react-router-dom";
import { useQueryClient } from "@tanstack/react-query";
import { PageContent } from "../../shell/layout/PageContent";
import { useExperience, toggle } from "../../app/experience";
import { Button } from "../../ui/Button";
import { Modal } from "../../ui/Modal";
import { TextInput } from "../../ui/FormControls";
import { historyRows, journal, purge, type Entry } from "./journal";
import { preview, type Preview } from "./recover";
import s from "../../shell/Experience.module.scss";
type Item = { entry: Entry; plan?: Preview; error?: string };
export default function HistoryPage() {
  const [partial, keep] = useState<string[]>([]);
  const trash = useLocation().pathname === "/trash",
    cache = useQueryClient(),
    prefs = useExperience();
  const [data, set] = useState<Entry[]>([]),
    [search, filter] = useState(""),
    [selected, pick] = useState<string[]>([]),
    [open, show] = useState<Item[]>([]),
    [include, check] = useState<string[]>([]),
    [remove, del] = useState(false),
    [busy, work] = useState(false),
    [info, note] = useState("");
  useEffect(() => {
    pick([]);
    filter("");
    journal()
      .then(set)
      .catch((e) => note(String(e)));
  }, [trash]);
  const query = search.trim().toLowerCase();
  const list = historyRows(data, trash, Date.now(), prefs).filter((e) => e.title.toLowerCase().includes(query));
  // Selecting the whole log must never destroy items still in the recycle bin.
  const selectable = list.filter((e) => e.trash === trash);
  const chosen = selectable.filter((e) => selected.includes(e.id));
  async function review(rows: Entry[], destroy = false) {
    work(true);
    del(destroy);
    note("");
    const items: Item[] = [];
    for (const entry of rows.filter((e) => destroy || e.change)) {
      try {
        items.push({ entry, plan: destroy ? undefined : await preview(entry.change!) });
      } catch (e) {
        items.push({ entry, error: String(e) });
      }
    }
    keep(items.filter((i) => i.plan?.safeApply).map((i) => i.entry.id));
    check(items.filter((i) => !i.error && !i.plan?.conflict).map((i) => i.entry.id));
    show(items);
    work(false);
  }
  async function apply() {
    work(true);
    const done: string[] = [],
      errors: string[] = [];
    try {
      for (const item of open.filter((i) => include.includes(i.entry.id))) {
        try {
          if (!remove) await (partial.includes(item.entry.id) ? item.plan!.safeApply! : item.plan!.apply)();
          done.push(item.entry.id);
        } catch (e) {
          errors.push(item.entry.title + " · " + String(e));
        }
      }
      set(
        await journal((rows) =>
          remove
            ? purge(rows, done)
            : rows.map((e) =>
                done.includes(e.id)
                  ? { ...e, trash: false, change: undefined, title: e.title + " · " + t("已恢复") }
                  : e,
              ),
        ),
      );
      if (!remove) void cache.invalidateQueries();
      show([]);
      pick([]);
      note([t("已完成") + " " + done.length, ...errors].join(" · "));
    } catch (e) {
      note(String(e));
    } finally {
      work(false);
    }
  }
  const tools = (
    <div className={s.block}>
      <div className={s.actions}>
        <div className={s.main}>
          <TextInput placeholder={t("搜索")} value={search} onChange={(e) => filter(e.target.value)} />
        </div>
        <Button
          size="small"
          disabled={!selectable.length}
          onClick={() => pick(chosen.length === selectable.length ? [] : selectable.map((e) => e.id))}
        >
          {t("全选")}
        </Button>
        <Button size="small" disabled={busy || !chosen.some((e) => e.change)} onClick={() => void review(chosen)}>
          {t("预览恢复")}
        </Button>
        <Button size="small" disabled={busy || !chosen.length} onClick={() => void review(chosen, true)}>
          {t("彻底删除")}
        </Button>
        <ShortcutLink to={trash ? "/history" : "/trash"}>{trash ? t("操作历史") : t("回收站")}</ShortcutLink>
      </div>
      <div className={s.sub}>
        {(new Blob([JSON.stringify(data)]).size / 1048576).toFixed(2)} / {prefs.maxMB} MB ·{" "}
        <Link to="/directory?tab=preferences">{t("保留设置")}</Link>
      </div>
      {new Blob([JSON.stringify(data)]).size > prefs.maxMB * 1048576 && (
        <div className={s.alert}>
          {t("达到空间上限时")} · {t("提醒我手动清理")}
        </div>
      )}
      {info && <div role="status">{info}</div>}
      {!list.length && <p>{t("暂无记录")}</p>}
    </div>
  );
  return (
    <>
      <PageContent
        title={trash ? t("回收站") : t("操作历史")}
        sections={[
          { key: "tools", estimatedHeight: 76, content: tools },
          ...list.map((e) => ({
            key: e.id,
            estimatedHeight: 64,
            content: (
              <div className={s.row}>
                <label className={s.main}>
                  {e.trash === trash && (
                    <input
                      type="checkbox"
                      checked={selected.includes(e.id)}
                      onChange={() => pick(toggle(selected, e.id))}
                    />
                  )}
                  <span>
                    {e.title}
                    <small>{new Date(e.time).toLocaleString()}</small>
                  </span>
                </label>
                {!trash && e.trash && <ShortcutLink to="/trash">{t("回收站")}</ShortcutLink>}
                {e.change ? (
                  <Button size="small" disabled={busy} onClick={() => void review([e])}>
                    {t("预览恢复")}
                  </Button>
                ) : (
                  <span className={s.sub}>{t("仅保留记录")}</span>
                )}
              </div>
            ),
          })),
        ]}
      />
      <Modal
        open={!!open.length}
        title={remove ? t("彻底删除后无法恢复") : t("预览恢复")}
        onClose={() => show([])}
        busy={busy}
        onSubmit={() => void apply()}
        submitDisabled={!include.length}
        submitLabel={remove ? t("彻底删除") : t("确认恢复")}
      >
        {open.map(({ entry, plan, error }) => (
          <div className={s.row} key={entry.id}>
            <label className={s.main}>
              <input
                type="checkbox"
                disabled={!!error}
                checked={include.includes(entry.id)}
                onChange={() => check(toggle(include, entry.id))}
              />
              <span className={s.main}>
                {entry.title}
                <small>{error ?? plan?.detail}</small>
                {plan?.conflict && !partial.includes(entry.id) && (
                  <strong className={s.warn}>{t("此后有修改，勾选会覆盖这些改动")}</strong>
                )}
              </span>
            </label>
            {plan?.safeApply && (
              <div className={s.control}>
                <Select
                  ariaLabel={t("恢复方式")}
                  value={partial.includes(entry.id) ? "keep" : "replace"}
                  onChange={(value) => {
                    if ((value === "keep") !== partial.includes(entry.id)) keep(toggle(partial, entry.id));
                  }}
                  options={[
                    { value: "keep", label: t("保留后续修改") },
                    { value: "replace", label: t("恢复全部修改") },
                  ]}
                />
              </div>
            )}
          </div>
        ))}
      </Modal>
    </>
  );
}
