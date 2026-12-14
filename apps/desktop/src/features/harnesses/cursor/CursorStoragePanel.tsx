import { useRef, useState } from "react";
import { controlApi } from "../../../api/client";
import type {
  QuotaLevel,
  StatisticsStorageScope,
  StorageJobKind,
  StorageTableUsage,
} from "../../../api/generated";
import {
  downloadConversationMarkdown,
  downloadPortableArchive,
  useCancelStorageJob,
  useClearStorageStatistics,
  useImportPortableArchive,
  usePinConversation,
  usePruneStorage,
  useResetRuntime,
  useStartStorageJob,
  useStorageConversations,
  useStorageEvents,
  useStorageJobs,
  useStorageQuota,
  useStorageReport,
  useStorageRetention,
  useStorageStatistics,
  useUpdateStorageQuota,
  useUpdateStorageRetention,
} from "../../../api/storage";
import { Button } from "../../../ui/Button";
import { ConfirmDialog } from "../../../ui/ConfirmDialog";
import { TextInput } from "../../../ui/FormControls";
import { formatBytes } from "../../../ui/ProgressBar";
import { Select } from "../../../ui/Select";
import { StatusBadge } from "../../../ui/StatusBadge";
import { Switch } from "../../../ui/Switch";
import { TitledCard } from "../../../ui/TitledCard";
import { useMessage } from "../../../ui/message";
import harnessStyles from "../HarnessPage.module.scss";
import styles from "./CursorStoragePanel.module.scss";

const GIB = 1024 * 1024 * 1024;

function formatDate(ms: number | null | undefined): string {
  if (!ms) return "—";
  return new Date(ms).toLocaleString();
}

function quotaLevelLabel(level: QuotaLevel): string {
  switch (level) {
    case "normal": return t("正常");
    case "elevated": return t("偏高（80%+）");
    case "high": return t("高水位（90%+）");
    case "critical": return t("存储压力");
  }
}

function jobKindLabel(kind: StorageJobKind): string {
  switch (kind) {
    case "cleanup": return t("安全清理");
    case "maintain": return t("数据库整理");
    case "verify": return t("完整性检查");
    case "reset_runtime": return t("重置运行时");
  }
}

export function CursorStoragePanel() {
  const message = useMessage();
  const quotaQuery = useStorageQuota();
  const reportQuery = useStorageReport();
  const statsQuery = useStorageStatistics();
  const retentionQuery = useStorageRetention();
  const conversationsQuery = useStorageConversations();
  const jobsQuery = useStorageJobs();
  const eventsQuery = useStorageEvents();

  const updateQuota = useUpdateStorageQuota();
  const updateRetention = useUpdateStorageRetention();
  const clearStats = useClearStorageStatistics();
  const pinConversation = usePinConversation();
  const pruneStorage = usePruneStorage();
  const startJob = useStartStorageJob();
  const cancelJob = useCancelStorageJob();
  const resetRuntime = useResetRuntime();
  const importArchive = useImportPortableArchive();

  const quota = quotaQuery.data ?? null;
  const report = reportQuery.data ?? null;
  const stats = statsQuery.data ?? null;
  const retention = retentionQuery.data ?? null;
  const conversations = conversationsQuery.data ?? [];
  const jobs = jobsQuery.data ?? [];
  const events = eventsQuery.data ?? [];

  const [quotaGiBDraft, setQuotaGiBDraft] = useState("");
  const [tableUsage, setTableUsage] = useState<StorageTableUsage | null>(null);
  const [loadingTables, setLoadingTables] = useState(false);
  const [confirmClearStats, setConfirmClearStats] = useState(false);
  const [clearScope, setClearScope] = useState<StatisticsStorageScope>("details");
  const [confirmReset, setConfirmReset] = useState(false);
  const [confirmEnableRetention, setConfirmEnableRetention] = useState(false);
  const [exportingArchive, setExportingArchive] = useState(false);
  const archiveInputRef = useRef<HTMLInputElement>(null);

  const reportError = (cause: unknown) =>
    message(cause instanceof Error ? cause.message : String(cause));

  const confirmRetentionChange = async () => {
    if (!retention) return;
    try {
      await updateRetention.mutateAsync({ ...retention, enabled: true });
      setConfirmEnableRetention(false);
    } catch (cause) {
      reportError(cause);
    }
  };

  const usagePercent = quota && quota.limit_bytes > 0
    ? Math.min(100, Math.round((quota.used_bytes / quota.limit_bytes) * 100))
    : 0;

  const saveQuota = async () => {
    const parsed = Number(quotaGiBDraft);
    if (!Number.isFinite(parsed) || parsed < 0.1 || parsed > 1024) {
      message(t("配额必须在 0.1 GiB 到 1024 GiB 之间"));
      return;
    }
    try {
      await updateQuota.mutateAsync(Math.round(parsed * GIB));
      setQuotaGiBDraft("");
      message(t("存储配额已更新"));
    } catch (cause) {
      reportError(cause);
    }
  };

  const launchJob = async (kind: StorageJobKind) => {
    try {
      await startJob.mutateAsync(kind);
      message(t("后台任务已启动：{kind}", { kind: jobKindLabel(kind) }));
    } catch (cause) {
      reportError(cause);
    }
  };

  const loadTables = async () => {
    try {
      setLoadingTables(true);
      setTableUsage(await controlApi.storageTables());
    } catch (cause) {
      reportError(cause);
    } finally {
      setLoadingTables(false);
    }
  };

  const exportArchive = async () => {
    try {
      setExportingArchive(true);
      await downloadPortableArchive();
      message(t("已导出 2.x 便携归档（不含密钥）"));
    } catch (cause) {
      reportError(cause);
    } finally {
      setExportingArchive(false);
    }
  };

  const handleImportFile = async (files: FileList | null) => {
    const file = files?.[0];
    if (!file) return;
    try {
      const result = await importArchive.mutateAsync({ file, overwrite: false });
      const base = t("归档导入完成：模型 {models}，对话 {conversations}", {
        models: result.models_imported,
        conversations: result.conversations_imported,
      });
      const detail = result.credential_required_count > 0
        ? `${base} · ${t("有 {count} 项凭据需重新填写", { count: result.credential_required_count })}`
        : base;
      message(detail, { duration: 6000 });
    } catch (cause) {
      reportError(cause);
    } finally {
      if (archiveInputRef.current) archiveInputRef.current.value = "";
    }
  };

  const togglePin = async (conversationId: string, pinned: boolean) => {
    try {
      await pinConversation.mutateAsync({ conversationId, pinned });
      message(pinned ? t("已置顶保护该对话") : t("已取消对话置顶保护"));
    } catch (cause) {
      reportError(cause);
    }
  };

  const deleteConversation = async (conversationId: string) => {
    try {
      const res = await pruneStorage.mutateAsync({ conversationIds: [conversationId], mode: "delete" });
      const first = res.outcomes[0];
      message(first?.disposition === "deleted"
        ? t("对话已删除")
        : t("无法删除该对话（可能正在运行或存在挂起工具回合）"));
    } catch (cause) {
      reportError(cause);
    }
  };

  const confirmRuntimeReset = async () => {
    try {
      const res = await resetRuntime.mutateAsync();
      setConfirmReset(false);
      message(res.scheduled
        ? t("已计划运行时重置：下次重启应用时生效，模型与凭据不会丢失。")
        : t("当前处于轻量内存模式，无需重置磁盘运行时。"), { duration: 5000 });
    } catch (cause) {
      reportError(cause);
    }
  };

  const quotaTone = quota?.level === "critical"
    ? "danger"
    : quota?.level === "high"
      ? "warning"
      : "success";

  const barFillClass = [
    styles.barFill,
    quota && quota.used_bytes > 0 ? styles.barFillActive : "",
    quota?.level === "critical"
      ? styles.barFillCritical
      : quota?.level === "high"
        ? styles.barFillHigh
        : "",
  ].filter(Boolean).join(" ");

  return (
    <div className={harnessStyles.page}>
      <TitledCard
        title={t("存储配额与占用")}
        action={quota && <StatusBadge tone={quotaTone}>{quotaLevelLabel(quota.level)}</StatusBadge>}
      >
        <div className={styles.quotaSection}>
          <div className={styles.quotaHeader}>
            <span className={styles.quotaValue}>
              {quota
                ? `${formatBytes(quota.used_bytes)} / ${formatBytes(quota.limit_bytes)} (${usagePercent}%)`
                : t("正在计算存储占用…")}
            </span>
            {quota?.free_bytes != null && (
              <small>{t("磁盘可用：{size}", { size: formatBytes(quota.free_bytes) })}</small>
            )}
          </div>
          <div className={styles.barTrack} role="progressbar" aria-valuenow={usagePercent} aria-valuemin={0} aria-valuemax={100}>
            <div className={barFillClass} style={{ width: `${usagePercent}%` }} />
          </div>
          {quota && (
            <div className={styles.categories}>
              <div className={styles.category}>
                <small>{t("运行时数据库")}</small>
                <strong>{formatBytes(quota.database_bytes)}</strong>
              </div>
              <div className={styles.category}>
                <small>{t("CAS 对象附件")}</small>
                <strong>{formatBytes(quota.object_bytes)}</strong>
              </div>
              <div className={styles.category}>
                <small>{t("派生缓存（Semble 等）")}</small>
                <strong>{formatBytes(quota.cache_bytes)}</strong>
              </div>
              <div className={styles.category}>
                <small>{t("建议配额")}</small>
                <strong>{formatBytes(quota.suggested_limit_bytes)}</strong>
              </div>
            </div>
          )}
        </div>
        <div className={styles.cardDivider}>
          <div className={harnessStyles.cardBody}>
            <div className={harnessStyles.row}>
              <div className={harnessStyles.rowLabel}>
                <strong>{t("自定义配额上限（GiB）")}</strong>
                <small>{t("达到 90% 高水位时自动回收缓存与无引用对象；置顶对话和配置永不自动删除。")}</small>
              </div>
              <div className={styles.actions}>
                <TextInput
                  className={styles.quotaInput}
                  type="number"
                  min={0.1}
                  max={1024}
                  step={0.5}
                  placeholder={quota ? String(Math.round((quota.limit_bytes / GIB) * 10) / 10) : "4"}
                  aria-label={t("配额上限（GiB）")}
                  value={quotaGiBDraft}
                  onChange={(event) => setQuotaGiBDraft(event.target.value)}
                />
                <Button size="small" variant="primary" disabled={!quotaGiBDraft || updateQuota.isPending} onClick={() => void saveQuota()}>
                  {t("保存配额")}
                </Button>
              </div>
            </div>
          </div>
        </div>
      </TitledCard>

      <TitledCard title={t("清理与归档")}>
        <div className={harnessStyles.cardBody}>
          <div className={harnessStyles.row}>
            <div className={harnessStyles.rowLabel}>
              <strong>{t("自动清理过期对话")}</strong>
              <small>{t("仅清理超过保留期、未置顶且未处于运行中的对话历史。")}</small>
            </div>
            <Switch
              label={t("自动清理过期对话")}
              checked={retention?.enabled ?? false}
              disabled={!retention || updateRetention.isPending}
              onChange={(enabled) => {
                if (!retention) return;
                if (enabled) {
                  setConfirmEnableRetention(true);
                } else {
                  void updateRetention.mutateAsync({ ...retention, enabled: false }).catch(reportError);
                }
              }}
            />
          </div>

          {retention?.enabled && (
            <div className={harnessStyles.row}>
              <div className={harnessStyles.rowLabel}>
                <strong>{t("未置顶对话保留天数")}</strong>
                <small>{t("置顶对话不受此限制。")}</small>
              </div>
              <div className={styles.selectControl}>
                <Select
                  ariaLabel={t("未置顶对话保留天数")}
                  value={String(retention.retention_days)}
                  options={[
                    { value: "30", label: t("30 天") },
                    { value: "90", label: t("90 天（默认）") },
                    { value: "180", label: t("180 天") },
                    { value: "365", label: t("365 天") },
                  ]}
                  onChange={(value) => {
                    void updateRetention.mutateAsync({ ...retention, retention_days: Number(value) }).catch(reportError);
                  }}
                />
              </div>
            </div>
          )}

          <div className={harnessStyles.row}>
            <div className={harnessStyles.rowLabel}>
              <strong>{t("一键安全清理")}</strong>
              <small>{t("在后台回收过期缓存、无引用对象与空闲页；关闭窗口后仍会继续完成。")}</small>
            </div>
            <Button size="small" variant="primary" disabled={startJob.isPending} onClick={() => void launchJob("cleanup")}>
              {t("运行安全清理")}
            </Button>
          </div>

          <div className={harnessStyles.row}>
            <div className={harnessStyles.rowLabel}>
              <strong>{t("调用统计记录")}</strong>
              <small>
                {stats
                  ? t("调用记录 {calls} 条 · 追踪记录 {traces} 条", { calls: stats.call_count, traces: stats.trace_count })
                  : t("计算中…")}
              </small>
            </div>
            <Button size="small" onClick={() => { setClearScope("details"); setConfirmClearStats(true); }}>
              {t("清理调用记录")}
            </Button>
          </div>

          <div className={harnessStyles.row}>
            <div className={harnessStyles.rowLabel}>
              <strong>{t("便携归档导出与导入")}</strong>
              <small>{t("导出含校验清单的非密配置、对话与附件，严禁导出 API Key 或密码；导入后需重新填写凭据。")}</small>
            </div>
            <div className={styles.actions}>
              <Button size="small" disabled={exportingArchive} onClick={() => void exportArchive()}>
                {exportingArchive ? t("正在导出…") : t("导出便携归档")}
              </Button>
              <Button size="small" disabled={importArchive.isPending} onClick={() => archiveInputRef.current?.click()}>
                {importArchive.isPending ? t("正在导入…") : t("导入便携归档")}
              </Button>
              <input
                ref={archiveInputRef}
                className={styles.hiddenInput}
                type="file"
                accept=".zip,application/zip"
                onChange={(event) => void handleImportFile(event.target.files)}
              />
            </div>
          </div>
        </div>
      </TitledCard>

      <TitledCard title={t("对话历史与置顶保护")}>
        {conversations.length === 0 ? (
          <div className={styles.empty}>{t("暂无本地对话记录。")}</div>
        ) : (
          <div className={harnessStyles.cardBody}>
            {conversations.map((conv) => (
              <div key={conv.conversation_id} className={styles.conversationRow}>
                <div className={styles.conversationMeta}>
                  <code>{conv.conversation_id}</code>
                  <small>
                    {t("{messages} 条消息 · {runs} 次运行 · {size} · 更新于 {time}", {
                      messages: conv.message_count,
                      runs: conv.run_count,
                      size: formatBytes(conv.payload_bytes),
                      time: formatDate(conv.last_active_ms),
                    })}
                    {conv.pinned ? ` · ${t("已置顶保护")}` : ""}
                    {conv.active_run_id ? ` · ${t("运行中")}` : ""}
                  </small>
                </div>
                <div className={styles.actions}>
                  <Button
                    size="small"
                    disabled={pinConversation.isPending}
                    onClick={() => void togglePin(conv.conversation_id, !conv.pinned)}
                  >
                    {conv.pinned ? t("取消置顶") : t("置顶保护")}
                  </Button>
                  <Button
                    size="small"
                    onClick={() => void downloadConversationMarkdown(conv.conversation_id).catch(reportError)}
                  >
                    {t("导出 Markdown")}
                  </Button>
                  <span data-expert-only>
                    <Button
                      size="small"
                      disabled={Boolean(conv.active_run_id) || conv.pinned || pruneStorage.isPending}
                      onClick={() => void deleteConversation(conv.conversation_id)}
                    >
                      {t("删除")}
                    </Button>
                  </span>
                </div>
              </div>
            ))}
          </div>
        )}
      </TitledCard>

      <div data-expert-only className={harnessStyles.page}>
        <TitledCard
          title={t("数据库内部状态与维护（专家）")}
          action={
            <div className={styles.actions}>
              <Button size="small" disabled={startJob.isPending} onClick={() => void launchJob("maintain")}>
                {t("整理空闲页")}
              </Button>
              <Button size="small" disabled={startJob.isPending} onClick={() => void launchJob("verify")}>
                {t("完整性检查")}
              </Button>
            </div>
          }
        >
          {report && (
            <div className={styles.categoriesThree}>
              <div className={styles.category}>
                <small>{t("主库 / WAL / SHM")}</small>
                <strong>{`${formatBytes(report.database_bytes)} / ${formatBytes(report.wal_bytes)} / ${formatBytes(report.shm_bytes)}`}</strong>
              </div>
              <div className={styles.category}>
                <small>{t("可回收空闲页")}</small>
                <strong>{formatBytes(report.freelist_count * report.page_size)}</strong>
              </div>
              <div className={styles.category}>
                <small>Auto Vacuum</small>
                <strong>{report.auto_vacuum === 2 ? "Incremental" : report.auto_vacuum === 1 ? "Full" : "None"}</strong>
              </div>
            </div>
          )}
          <div className={report ? styles.cardDivider : undefined}>
            <div className={harnessStyles.cardBody}>
              <div className={harnessStyles.row}>
                <div className={harnessStyles.rowLabel}>
                  <strong>{t("按表空间分布")}</strong>
                  <small>{t("按需扫描 SQLite dbstat；大型数据库超出页预算时会自动跳过。")}</small>
                </div>
                <Button size="small" disabled={loadingTables} onClick={() => void loadTables()}>
                  {loadingTables ? t("计算中…") : t("计算表占用")}
                </Button>
              </div>
            </div>
          </div>
          {tableUsage?.state === "ready" && (
            <div className={styles.tableWrap}>
              <table className={styles.table}>
                <thead>
                  <tr>
                    <th>{t("表名")}</th>
                    <th>{t("占用")}</th>
                  </tr>
                </thead>
                <tbody>
                  {tableUsage.tables.slice(0, 12).map((item) => (
                    <tr key={item.name}>
                      <td><code>{item.name}</code></td>
                      <td>{formatBytes(item.bytes)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          <div className={styles.cardDivider}>
            <div className={harnessStyles.cardBody}>
              <div className={harnessStyles.row}>
                <div className={harnessStyles.rowLabel}>
                  <strong>{t("重置运行时存储")}</strong>
                  <small>{t("下次启动时原子移走 runtime 目录并新建空库；配置库、模型、凭据与插件保持不变。")}</small>
                </div>
                <Button size="small" onClick={() => setConfirmReset(true)}>{t("计划重置运行时")}</Button>
              </div>
            </div>
          </div>
        </TitledCard>

        <TitledCard title={t("后台存储任务（专家）")}>
          {jobs.length === 0 ? (
            <div className={styles.empty}>{t("暂无存储任务记录。")}</div>
          ) : (
            <div className={styles.tableWrap}>
              <table className={styles.table}>
                <thead>
                  <tr>
                    <th>{t("任务类型")}</th>
                    <th>{t("状态")}</th>
                    <th>{t("进度")}</th>
                    <th>{t("摘要")}</th>
                    <th>{t("创建时间")}</th>
                    <th>{t("操作")}</th>
                  </tr>
                </thead>
                <tbody>
                  {jobs.map((job) => (
                    <tr key={job.job_id}>
                      <td>{jobKindLabel(job.kind)}</td>
                      <td>{job.status}</td>
                      <td>{`${job.progress_percent}%`}</td>
                      <td>{job.error_message || job.summary || "—"}</td>
                      <td>{formatDate(job.created_at_ms)}</td>
                      <td>
                        {(job.status === "pending" || job.status === "running") && (
                          <Button size="small" onClick={() => void cancelJob.mutateAsync(job.job_id).catch(reportError)}>
                            {t("取消")}
                          </Button>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </TitledCard>

        <TitledCard title={t("清理审计日志（专家）")}>
          {events.length === 0 ? (
            <div className={styles.empty}>{t("暂无清理审计事件。")}</div>
          ) : (
            <div className={styles.tableWrap}>
              <table className={styles.table}>
                <thead>
                  <tr>
                    <th>{t("时间")}</th>
                    <th>{t("触发方式")}</th>
                    <th>{t("动作")}</th>
                    <th>{t("分类")}</th>
                    <th>{t("回收字节")}</th>
                  </tr>
                </thead>
                <tbody>
                  {events.slice(0, 30).map((event) => (
                    <tr key={event.event_id}>
                      <td>{formatDate(event.at_ms)}</td>
                      <td>{event.trigger}</td>
                      <td><code>{event.action}</code></td>
                      <td>{event.category}</td>
                      <td>{formatBytes(event.bytes)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </TitledCard>
      </div>

      <ConfirmDialog
        open={confirmEnableRetention}
        title={t("开启自动清理过期对话？")}
        busy={updateRetention.isPending}
        cancelLabel={t("暂不开启")}
        confirmLabel={t("开启自动清理")}
        onCancel={() => setConfirmEnableRetention(false)}
        onConfirm={() => void confirmRetentionChange()}
      >
        <p>{t("超过保留期、未置顶且未处于运行中的对话历史会被自动删除，删除后无法恢复。")}</p>
      </ConfirmDialog>

      <ConfirmDialog
        open={confirmClearStats}
        title={clearScope === "all" ? t("确定要清理全部统计数据吗？") : t("确定要清理详细记录吗？")}
        busy={clearStats.isPending}
        cancelLabel={t("取消")}
        confirmLabel={t("确认清理")}
        onCancel={() => setConfirmClearStats(false)}
        onConfirm={() => {
          void clearStats.mutateAsync(clearScope).then(() => {
            setConfirmClearStats(false);
            message(clearScope === "all" ? t("全部统计数据已清理") : t("详细记录已清理"));
          }).catch(reportError);
        }}
      >
        <Select
          value={clearScope}
          ariaLabel={t("清理范围")}
          options={[
            { value: "details", label: t("仅清理详细记录") },
            { value: "all", label: t("清理全部统计数据") },
          ]}
          onChange={(value) => setClearScope(value as StatisticsStorageScope)}
        />
      </ConfirmDialog>

      <ConfirmDialog
        open={confirmReset}
        title={t("确定计划重置运行时存储吗？")}
        busy={resetRuntime.isPending}
        cancelLabel={t("取消")}
        confirmLabel={t("确认计划重置")}
        onCancel={() => setConfirmReset(false)}
        onConfirm={() => void confirmRuntimeReset()}
      >
        <p>{t("下次启动时会将整个 runtime 目录移至备份位置并创建全新运行时数据库。已配置的模型、系统凭据库中的密钥与插件设置不会受影响。")}</p>
      </ConfirmDialog>
    </div>
  );
}
