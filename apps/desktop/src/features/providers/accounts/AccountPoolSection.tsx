import { useEffect, useMemo, useRef, useState } from "react";
import { controlApi, openExternalUrl } from "../../../api/client";
import type {
  PluginImportFile,
  PluginResourceAction,
  PluginResourceDescriptor,
  PluginResourceSettingsRequest,
  PluginResourceView,
} from "../../../api/generated";
import {
  exportPluginResources,
  importPluginResources,
  pluginText,
  useRefreshPlugin,
} from "../../../api/plugins";
import { preferences, useAccountDisplayMode, type AccountDisplayMode } from "../../../app/preferences";
import { useI18n } from "../../../i18n/store";
import { Button } from "../../../ui/Button";
import { TextInput } from "../../../ui/FormControls";
import { Icon } from "../../../ui/Icon";
import { addIcon } from "../../../ui/icons";
import { SegmentedGroup } from "../../../ui/SegmentedGroup";
import { useMessage } from "../../../ui/message";
import { AccountAddDrawer } from "./AccountAddDrawer";
import { AccountCard } from "./AccountCard";
import { CustomConcurrencyModal } from "./ConcurrencyMenu";
import styles from "./AccountPool.module.scss";

const PAGE_SIZE = 10;
const AUTO_REFRESH_TTL_MS = 5 * 60_000;
const AUTO_REFRESH_CONCURRENCY = 3;

export function AccountPoolSection({
  pluginId,
  loginBrowser,
  resource,
  busyKey,
  onAction,
  onRefresh,
  onUpdateSettings,
  onDelete,
}: {
  pluginId: string;
  loginBrowser?: string | null;
  resource: PluginResourceDescriptor;
  busyKey: string | null;
  onAction: (item: PluginResourceView, action: PluginResourceAction) => void;
  onRefresh: (item: PluginResourceView) => void;
  onUpdateSettings: (item: PluginResourceView, request: PluginResourceSettingsRequest) => void;
  onDelete: (item: PluginResourceView) => void;
}) {
  const { locale } = useI18n();
  const refreshPlugin = useRefreshPlugin();
  const message = useMessage();
  const accountDisplayMode = useAccountDisplayMode();
  const importInput = useRef<HTMLInputElement>(null);

  const [query, setQuery] = useState("");
  const [page, setPage] = useState(1);
  const [addOpen, setAddOpen] = useState(resource.resources.length === 0);
  const [importing, setImporting] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [customTarget, setCustomTarget] = useState<PluginResourceView | null>(null);
  const [customValue, setCustomValue] = useState("");
  const attemptedAutoRefresh = useRef<Map<string, number>>(new Map());

  const filtered = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return resource.resources;
    return resource.resources.filter((item) => item.displayName.toLowerCase().includes(needle));
  }, [resource.resources, query]);

  const pageCount = Math.max(1, Math.ceil(filtered.length / PAGE_SIZE));
  const clampedPage = Math.min(page, pageCount);
  const visible = filtered.slice((clampedPage - 1) * PAGE_SIZE, clampedPage * PAGE_SIZE);
  const modes: { value: AccountDisplayMode; label: string }[] = [
    { value: "partial", label: t("部分打码") },
    { value: "full", label: t("全部显示") },
    { value: "blur", label: t("完全打码") },
  ];

  useEffect(() => setPage(1), [query]);

  // 仅对 state=ready 且（无指标或超过 5 分钟 TTL）的账号，以最多 3 并发静默刷新，
  // 全部 settled 后仅失效当前 pluginId 缓存。
  useEffect(() => {
    if (pluginId === "dev.crbyok.codex-plan" || !resource.canRefresh) return;
    const now = Date.now();
    const targets = resource.resources.filter((item) => {
      if (item.state.status !== "ready") return false;
      const lastAttempt = attemptedAutoRefresh.current.get(item.id) ?? 0;
      if (now - lastAttempt < AUTO_REFRESH_TTL_MS) return false;
      if (item.metrics.length === 0) return true;
      return item.usageFetchedAtMs != null && now - item.usageFetchedAtMs >= AUTO_REFRESH_TTL_MS;
    });
    if (targets.length === 0) return;

    for (const item of targets) attemptedAutoRefresh.current.set(item.id, now);
    let cancelled = false;
    void (async () => {
      let refreshedAny = false;
      let cursor = 0;
      const workers = Array.from(
        { length: Math.min(AUTO_REFRESH_CONCURRENCY, targets.length) },
        async () => {
          while (!cancelled) {
            const index = cursor;
            cursor += 1;
            if (index >= targets.length) break;
            const item = targets[index];
            try {
              await controlApi.pluginsRefreshResource(pluginId, resource.type, item.id);
              refreshedAny = true;
            } catch {
              // 自动刷新失败静默忽略；用户可手动点刷新查看具体报错。
            }
          }
        },
      );
      await Promise.allSettled(workers);
      if (!cancelled && refreshedAny) {
        await refreshPlugin(pluginId);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [pluginId, resource.canRefresh, resource.resources, resource.type, refreshPlugin]);

  const handleDirectImportFiles = async (files: FileList | null) => {
    if (!files?.length || !resource.import) return;
    setImporting(true);
    try {
      const entries: PluginImportFile[] = await Promise.all(
        [...files].map(async (file) => ({ name: file.name, content: await file.text() })),
      );
      const result = await importPluginResources(pluginId, resource.type, entries);
      await refreshPlugin(pluginId, { includeCatalog: true });
      if (result.modelSyncError) {
        message(t("账号已保存，但同步模型失败：{error}", { error: result.modelSyncError }), { duration: 5000 });
      } else {
        message(t("导入完成：新增 {added}，更新 {updated}", { added: result.added, updated: result.updated }));
      }
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    } finally {
      setImporting(false);
      if (importInput.current) importInput.current.value = "";
    }
  };

  const handleExport = async () => {
    if (exporting || resource.resources.length === 0) return;
    setExporting(true);
    try {
      await exportPluginResources(pluginId, resource.type);
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    } finally {
      setExporting(false);
    }
  };

  const resourceActions = resource.actions.filter((action) => action.target === "resource");
  const canAdd = resource.add.length > 0 || Boolean(resource.import);

  return (
    <section className={styles.section}>
      <div className={styles.sectionHeader}>
        <div className={styles.sectionTitle}>
          <strong>{pluginText(resource.displayName, locale)}</strong>
          <span>{t("{count} 个账号", { count: resource.resources.length })}</span>
        </div>

        {resource.resources.length > 0 && (
          <div className={styles.toolbar}>
            {resource.resources.length > PAGE_SIZE && (
              <TextInput
                aria-label={t("搜索资源")}
                placeholder={t("搜索资源")}
                value={query}
                onChange={(event) => setQuery(event.target.value)}
              />
            )}
            <SegmentedGroup ariaLabel={t("插件账号显示")}>
              {modes.map((option) => (
                <button
                  key={option.value}
                  type="button"
                  aria-pressed={accountDisplayMode === option.value}
                  onClick={() => preferences.setAccountDisplayMode(option.value)}
                >
                  {option.label}
                </button>
              ))}
            </SegmentedGroup>
          </div>
        )}
      </div>

      <div className={styles.list}>
        {visible.map((item) => {
          const runningActionId = busyKey?.startsWith(`action:${item.id}:`)
            ? busyKey.slice(`action:${item.id}:`.length)
            : null;
          return (
            <AccountCard
              manual={pluginId === "dev.crbyok.codex-plan"}
              key={item.id}
              item={item}
              locale={locale}
              defaultMaxConcurrency={resource.defaultMaxConcurrency ?? null}
              accountDisplayMode={accountDisplayMode}
              actions={resourceActions}
              canRefresh={resource.canRefresh}
              disabled={busyKey !== null}
              refreshing={busyKey === `refresh:${item.id}`}
              runningActionId={runningActionId}
              onAction={(action) => onAction(item, action)}
              onRefresh={() => onRefresh(item)}
              onUpdateSettings={(request) => onUpdateSettings(item, request)}
              onOpenCustomConcurrency={() => {
                const current =
                  item.maxConcurrency && item.maxConcurrency > 0
                    ? String(item.maxConcurrency)
                    : resource.defaultMaxConcurrency
                      ? String(resource.defaultMaxConcurrency)
                      : "";
                setCustomValue(current);
                setCustomTarget(item);
              }}
              onDelete={() => onDelete(item)}
            />
          );
        })}
        {visible.length === 0 && !addOpen && (
          <span className={styles.empty}>{t("还没有资源，请先添加。")}</span>
        )}
      </div>

      {pageCount > 1 && (
        <div className={styles.pagination}>
          <Button size="small" disabled={clampedPage <= 1} onClick={() => setPage((c) => c - 1)}>
            {t("上一页")}
          </Button>
          <span>{t("第 {page} / {total} 页", { page: clampedPage, total: pageCount })}</span>
          <Button size="small" disabled={clampedPage >= pageCount} onClick={() => setPage((c) => c + 1)}>
            {t("下一页")}
          </Button>
        </div>
      )}

      {canAdd && (
        <div className={styles.footerActions}>
          <Button size="small" onClick={() => setAddOpen((open) => !open)}>
            <Icon icon={addIcon} size="1em" />
            {addOpen ? t("收起添加面板") : t("添加账号")}
          </Button>
          {resource.import && (
            <>
              <Button
                size="small"
                disabled={importing}
                onClick={() => importInput.current?.click()}
              >
                {importing ? t("正在导入…") : t("从文件导入…")}
              </Button>
              <input
                ref={importInput}
                type="file"
                hidden
                accept={resource.import.accept.join(",")}
                multiple={resource.import.multiple}
                onChange={(event) => void handleDirectImportFiles(event.target.files)}
              />
            </>
          )}
          {pluginId === "dev.crbyok.codex-plan" ? (
            <Button size="small" onClick={() => void openExternalUrl("https://chatgpt.com/settings/usage").catch((cause) => message(cause instanceof Error ? cause.message : String(cause)))}>
              {t("查看 ChatGPT 用量")}
            </Button>
          ) : resource.resources.length > 0 && (
            <Button size="small" disabled={exporting} onClick={() => void handleExport()}>
              {exporting ? t("正在导出…") : t("导出账号")}
            </Button>
          )}
        </div>
      )}

      {addOpen && canAdd && (
        <AccountAddDrawer
          pluginId={pluginId}
          loginBrowser={loginBrowser}
          resource={resource}
          onClose={() => setAddOpen(false)}
        />
      )}

      <CustomConcurrencyModal
        open={customTarget !== null}
        value={customValue}
        busy={busyKey !== null}
        onChange={setCustomValue}
        onClose={() => setCustomTarget(null)}
        onSubmit={(limit) => {
          if (!customTarget) return;
          const target = customTarget;
          setCustomTarget(null);
          onUpdateSettings(target, { concurrencyMode: "custom", maxConcurrency: limit });
        }}
      />
    </section>
  );
}
