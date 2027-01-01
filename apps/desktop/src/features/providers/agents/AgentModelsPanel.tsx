import { useState } from "react";
import type { PluginDescriptor } from "../../../api/generated";
import { useAgentModels } from "../../../api/plugins";
import { Button } from "../../../ui/Button";
import { Card } from "../../../ui/Card";
import { TextInput } from "../../../ui/FormControls";
import { SegmentedGroup } from "../../../ui/SegmentedGroup";
import { ModelChip } from "../models/ModelChip";
import styles from "../models/ModelChipSelector.module.scss";
import agentStyles from "./AgentPanel.module.scss";

export function AgentModelsPanel({ plugin, busy, onChange, onOpenAccounts }: {
  plugin: PluginDescriptor;
  busy: boolean;
  onChange: (hidden: string[]) => void;
  onOpenAccounts: () => void;
}) {
  const enabled = plugin.enabled ?? true;
  const catalog = useAgentModels(plugin.id, enabled);
  const [query, setQuery] = useState("");
  const [selectedOnly, setSelectedOnly] = useState(false);
  const models = catalog.data?.items ?? [];
  const hidden = new Set(plugin.hiddenCursorModels);
  const selected = models.filter(({ id }) => !hidden.has(id)).length;
  const needle = query.trim().toLowerCase();
  const matches = models.filter(({ id, name }) =>
    (!selectedOnly || !hidden.has(id)) && (!needle || name.toLowerCase().includes(needle) || id.toLowerCase().includes(needle)));
  const disabled = busy || catalog.isFetching;
  function setVisible(ids: string[], visible: boolean) {
    // Keep preferences for models temporarily unavailable on this account.
    const next = new Set(hidden);
    for (const id of ids) {
      if (visible) next.delete(id);
      else next.add(id);
    }
    onChange([...next]);
  }

  return (
    <Card className={styles.panel}>
      <div className={styles.header}>
        <div className={styles.titleGroup}>
          <strong>{t("Cursor 模型列表")}</strong>
          <span>{plugin.id === "dev.crbyok.codex-plan" ? "Codex · App Server" : "Antigravity · ACP"}</span>
        </div>
        <Button size="small" disabled={!enabled || disabled} onClick={() => void catalog.refetch()}>
          {catalog.isFetching ? t("正在同步…") : t("同步模型")}
        </Button>
      </div>
      <div className={agentStyles.note}>
        {t("勾选的模型会在刷新 Cursor 模型列表后显示。设置在此插件的账号间共用，不影响独立对话和子 Agent。")}
      </div>
      {!enabled ? (
        <div className={styles.empty}>{t("请先启用插件。")}</div>
      ) : (
        <>
          {(!plugin.cursorAcp || (!models.length && !catalog.isFetching)) && (
            <div className={agentStyles.row}>
              <span className={agentStyles.note}>
                {!models.length && !catalog.isFetching
                  ? t("未获取到模型。请检查登录账号和官方 CLI，再同步模型。")
                  : t("Cursor 显示开关已关闭，仍可预先选择模型。")}
              </span>
              <Button size="small" onClick={onOpenAccounts}>{t("插件账号")}</Button>
            </div>
          )}
          {catalog.isError && <span role="alert" className={agentStyles.error}>{t("模型同步失败，请重试。")}</span>}
          {models.length > 0 && (
            <>
              <div className={styles.toolbar}>
                <SegmentedGroup ariaLabel={t("筛选模型")}>
                  <button type="button" aria-pressed={!selectedOnly} onClick={() => setSelectedOnly(false)}>
                    {t("全部 ({count})", { count: models.length })}
                  </button>
                  <button type="button" aria-pressed={selectedOnly} onClick={() => setSelectedOnly(true)}>
                    {t("仅所选 ({count})", { count: selected })}
                  </button>
                </SegmentedGroup>
                <div className={styles.search}>
                  <TextInput aria-label={t("筛选模型名称")} placeholder={t("搜索模型…")}
                    value={query} onChange={(event) => setQuery(event.target.value)} />
                </div>
                <Button size="small" disabled={disabled || selected === models.length}
                  onClick={() => setVisible(models.map(({ id }) => id), true)}>{t("全选")}</Button>
                <Button size="small" disabled={disabled || !selected}
                  onClick={() => setVisible(models.map(({ id }) => id), false)}>{t("全不选")}</Button>
              </div>
              <div className={styles.chips}>
                {matches.map(({ id, name }) => (
                  <ModelChip key={id} selected={!hidden.has(id)} disabled={disabled}
                    title={id} onClick={() => setVisible([id], hidden.has(id))}>
                    <span>{name}</span>
                  </ModelChip>
                ))}
              </div>
              {!matches.length && <div className={styles.empty}>{t("没有匹配的模型")}</div>}
            </>
          )}
        </>
      )}
    </Card>
  );
}
