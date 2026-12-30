import { useState } from "react";
import type { ProviderDraft } from "./ProviderConnectionPanel";
import { readLocal, writeLocal } from "../../app/experience";
import { Button } from "../../ui/Button";
import s from "../../shell/Experience.module.scss";

// Connection credentials, URLs, icons, headers and request bodies never enter a draft.
export function ordinaryFields({ form }: ProviderDraft) {
  const { name, type, enabled_clients } = form;
  return { name, type, enabled_clients };
}
type Fields = ReturnType<typeof ordinaryFields>;
type Saved = { scope: string; original: Fields; edited: Fields };
const key = "provider-drafts";
export const providerDrafts = () => readLocal<Record<string, Saved>>(key, {});
export function persistProvider(id: string, snapshot?: Saved) {
  const all = providerDrafts();
  if (snapshot) all[id] = snapshot;
  else delete all[id];
  return writeLocal(key, all);
}
export function ProviderDraftReview({
  value,
  current,
  scope,
  onApply,
  onDiscard,
}: {
  value: Saved;
  current: ProviderDraft;
  scope: string;
  onApply: (draft: ProviderDraft) => void;
  onDiscard: () => void;
}) {
  const fields = ordinaryFields(current);
  const names = { name: t("供应商名称"), type: t("协议"), enabled_clients: t("客户端") };
  const changed = (Object.keys(names) as (keyof Fields)[]).filter(
    (k) => JSON.stringify(value.edited[k]) !== JSON.stringify(value.original[k]),
  );
  const safe = changed.filter(
    (k) => scope === value.scope && JSON.stringify(fields[k]) === JSON.stringify(value.original[k]),
  );
  const [selected, check] = useState(safe);
  return (
    <div className={s.box}>
      <div className={s.row}>
        <strong>{t("继续编辑")}</strong>
        <span className={s.sub}>{t("草稿仅保留名称、协议和客户端，请核对地址与凭据。")}</span>
      </div>
      {changed.map((k) => (
        <label className={s.row} key={k}>
          <input
            type="checkbox"
            checked={selected.includes(k)}
            onChange={() => check(selected.includes(k) ? selected.filter((i) => i !== k) : [...selected, k])}
          />
          <span className={s.main}>
            {names[k]}
            <small>
              {t("原值")} {String(value.original[k] ?? "—")} · {t("当前")} {String(fields[k] ?? "—")} · {t("草稿")}{" "}
              {String(value.edited[k] ?? "—")}
            </small>
          </span>
          {!safe.includes(k) && <span className={s.warn}>{t("需检查")}</span>}
        </label>
      ))}
      <div className={s.row}>
        <Button
          size="small"
          disabled={!selected.length}
          onClick={() =>
            onApply({
              ...current,
              form: { ...current.form, ...Object.fromEntries(selected.map((k) => [k, value.edited[k]])) },
            })
          }
        >
          {t("继续编辑")}
        </Button>
        <Button size="small" onClick={onDiscard}>
          {t("丢弃草稿")}
        </Button>
      </div>
    </div>
  );
}
