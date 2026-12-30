import { useEffect, useMemo, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { useQueryClient } from "@tanstack/react-query";
import { controlApi } from "../../api/client";
import type {
  ArchiveImportResult,
  QuotaLevel,
  StatisticsStorageScope,
  StorageConversation,
  StorageConversationFilter,
  StorageConversationSort,
  StorageJobKind,
  StoragePruneMode,
  StorageTableUsage,
} from "../../api/generated";
import {
  downloadConversationMarkdown,
  downloadPortableArchive,
  openDataDir,
  useCancelStorageJob,
  useClearStorageLogs,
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
} from "../../api/storage";
import { useApiScope } from "../../app/ApiScope";
import { Button } from "../../ui/Button";
import { Checkbox } from "../../ui/Checkbox";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import { TextInput } from "../../ui/FormControls";
import { Modal } from "../../ui/Modal";
import { formatBytes } from "../../ui/ProgressBar";
import { SegmentedGroup } from "../../ui/SegmentedGroup";
import { Select } from "../../ui/Select";
import { SettingRow } from "../../ui/SettingRow";
import { StatusBadge } from "../../ui/StatusBadge";
import { Switch } from "../../ui/Switch";
import { TitledCard } from "../../ui/TitledCard";
import { VirtualList } from "../../ui/VirtualList";
import { useMessage } from "../../ui/message";
import { ConversationPreviewModal } from "./ConversationPreviewModal";
import settingsStyles from "./SettingsPage.module.scss";
import styles from "./StorageSettingsSection.module.scss";

const GIB = 1024 * 1024 * 1024;
const CONV_ROW_HEIGHT = 68;
const CONV_PAGE_STEP = 100;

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

function jobStageLabel(summary: string): string {
  if (summary.includes("caches, call details, and logs")) return t("正在清理过期缓存、调用明细与旧日志…");
  if (summary.includes("reclaiming database freelist")) return t("正在回收数据库空闲页…");
  if (summary.includes("incremental vacuum")) return t("正在整理空闲页并截断 WAL…");
  if (summary.includes("integrity")) return t("正在校验数据库完整性与外键…");
  return t("正在后台执行…");
}

function segmentWidths(databaseBytes: number, objectBytes: number, cacheBytes: number, limitBytes: number) {
  if (limitBytes <= 0) return { db: 0, obj: 0, cache: 0 };
  const rawDb = (databaseBytes / limitBytes) * 100;
  const rawObj = (objectBytes / limitBytes) * 100;
  const rawCache = (cacheBytes / limitBytes) * 100;
  const total = rawDb + rawObj + rawCache;
  const scale = total > 100 ? 100 / total : 1;
  return {
    db: rawDb * scale,
    obj: rawObj * scale,
    cache: rawCache * scale,
  };
}

export function StorageSettingsSection({
  onNavigateSection,
}: {
  onNavigateSection?: (section: "privacy" | "advanced") => void;
} = {}) {
  const navigate = useNavigate();
  const message = useMessage();
  const scope = useApiScope();
  const queryClient = useQueryClient();

  const [sort, setSort] = useState<StorageConversationSort>("size_desc");
  const [filter, setFilter] = useState<StorageConversationFilter>("all");
  const [searchDraft, setSearchDraft] = useState("");
  const [searchQuery, setSearchQuery] = useState("");
  const [convLimit, setConvLimit] = useState(CONV_PAGE_STEP);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [pendingPrune, setPendingPrune] = useState<{ ids: string[]; mode: StoragePruneMode } | null>(null);
  const [previewConvId, setPreviewConvId] = useState<string | null>(null);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      setSearchQuery(searchDraft.trim());
      setConvLimit(CONV_PAGE_STEP);
    }, 250);
    return () => window.clearTimeout(timer);
  }, [searchDraft]);

  const conversationsParams = useMemo(() => ({
    sort,
    filter,
    q: searchQuery || undefined,
    limit: convLimit,
    offset: 0,
  }), [sort, filter, searchQuery, convLimit]);

  const quotaQuery = useStorageQuota();
  const reportQuery = useStorageReport();
  const statsQuery = useStorageStatistics();
  const retentionQuery = useStorageRetention();
  const conversationsQuery = useStorageConversations(conversationsParams);
  const jobsQuery = useStorageJobs();
  const eventsQuery = useStorageEvents();

  const updateQuota = useUpdateStorageQuota();
  const updateRetention = useUpdateStorageRetention();
  const clearStats = useClearStorageStatistics();
  const clearLogs = useClearStorageLogs();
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
  const conversationList = conversationsQuery.data ?? null;
  const conversations = useMemo(() => conversationList?.items ?? [], [conversationList]);
  const totalConversationCount = conversationList?.total_count ?? conversations.length;
  const filteredConversationCount = conversationList?.filtered_count ?? conversations.length;
  const totalConversationBytes = (conversationList?.total_bytes ?? 0)
    + (conversationList?.total_attachment_bytes ?? 0);
  const jobs = useMemo(() => jobsQuery.data ?? [], [jobsQuery.data]);
  const events = eventsQuery.data ?? [];

  const activeJobs = useMemo(
    () => jobs.filter((job) => job.status === "pending" || job.status === "running"),
    [jobs],
  );
  const cleanupRunning = activeJobs.some((job) => job.kind === "cleanup");

  // Surface completion feedback when a tracked background job finishes.
  const trackedJobsRef = useRef<Set<string>>(new Set());
  useEffect(() => {
    for (const job of activeJobs) {
      trackedJobsRef.current.add(job.job_id);
    }
    if (trackedJobsRef.current.size === 0) return;
    let finishedAny = false;
    for (const job of jobs) {
      if (!trackedJobsRef.current.has(job.job_id)) continue;
      if (job.status === "succeeded" || job.status === "failed" || job.status === "cancelled") {
        trackedJobsRef.current.delete(job.job_id);
        finishedAny = true;
        if (job.status === "succeeded") {
          const reclaimed = typeof (job.result_json as { reclaimed_bytes?: unknown } | null)?.reclaimed_bytes === "number"
            ? (job.result_json as { reclaimed_bytes: number }).reclaimed_bytes
            : null;
          message(
            reclaimed !== null && reclaimed > 0
              ? t("{kind}完成，已释放 {size}", { kind: jobKindLabel(job.kind), size: formatBytes(reclaimed) })
              : t("{kind}已完成", { kind: jobKindLabel(job.kind) }),
            { duration: 5000 },
          );
        } else if (job.status === "failed") {
          message(t("{kind}失败：{error}", {
            kind: jobKindLabel(job.kind),
            error: job.error_message || t("未知错误"),
          }), { duration: 6000 });
        }
      }
    }
    if (finishedAny) {
      void queryClient.invalidateQueries({ queryKey: ["byok", scope, "storage"] });
    }
  }, [activeJobs, jobs, message, queryClient, scope]);

  const [quotaGiBDraft, setQuotaGiBDraft] = useState("");
  const [tableUsage, setTableUsage] = useState<StorageTableUsage | null>(null);
  const [loadingTables, setLoadingTables] = useState(false);
  const [confirmClearStats, setConfirmClearStats] = useState(false);
  const [clearScope, setClearScope] = useState<StatisticsStorageScope>("details");
  const [confirmReset, setConfirmReset] = useState(false);
  const [confirmEnableRetention, setConfirmEnableRetention] = useState(false);
  const [exportModalOpen, setExportModalOpen] = useState(false);
  const [exportIncludeConversations, setExportIncludeConversations] = useState(false);
  const [exportingArchive, setExportingArchive] = useState(false);
  const [importModalOpen, setImportModalOpen] = useState(false);
  const [importOverwrite, setImportOverwrite] = useState(false);
  const [importFile, setImportFile] = useState<File | null>(null);
  const [importReport, setImportReport] = useState<ArchiveImportResult | null>(null);
  const archiveInputRef = useRef<HTMLInputElement>(null);

  const reportError = (cause: unknown) =>
    message(cause instanceof Error ? cause.message : String(cause));

  const selectableItems = useMemo(
    () => conversations.filter((conv) => !conv.pinned && !conv.active_run_id),
    [conversations],
  );
  const allVisibleSelected = selectableItems.length > 0
    && selectableItems.every((conv) => selectedIds.has(conv.conversation_id));

  const selectedSummary = useMemo(() => {
    let count = 0;
    let bytes = 0;
    const truncatableIds: string[] = [];
    const deletableIds: string[] = [];
    for (const conv of conversations) {
      if (selectedIds.has(conv.conversation_id) && !conv.pinned && !conv.active_run_id) {
        count += 1;
        bytes += conv.payload_bytes + (conv.attachment_bytes ?? 0);
        deletableIds.push(conv.conversation_id);
        if (conv.message_count > 20) {
          truncatableIds.push(conv.conversation_id);
        }
      }
    }
    return { count, bytes, truncatableIds, deletableIds };
  }, [conversations, selectedIds]);

  const localModelsBytes = quota?.local_models_bytes ?? 0;
  const pluginsBytes = quota?.plugins_bytes ?? 0;
  const logsBytes = quota?.logs_bytes ?? 0;
  const configBytes = quota?.config_bytes ?? 0;
  const reclaimableBytes = quota?.reclaimable_bytes ?? 0;

  const isLiteMode = Boolean(quota && !quota.enabled);
  const usagePercent = quota && quota.limit_bytes > 0
    ? Math.round((quota.used_bytes / quota.limit_bytes) * 100)
    : 0;
  const segments = quota
    ? segmentWidths(quota.database_bytes, quota.object_bytes, quota.cache_bytes, quota.limit_bytes)
    : { db: 0, obj: 0, cache: 0 };

  const statsDetailBytes = (stats?.detail_bytes ?? 0) + (stats?.trace_artifact_bytes ?? 0);

  const confirmRetentionChange = async () => {
    if (!retention) return;
    try {
      await updateRetention.mutateAsync({ ...retention, enabled: true });
      setConfirmEnableRetention(false);
    } catch (cause) {
      reportError(cause);
    }
  };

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

  const handleClearLogs = async () => {
    try {
      const result = await clearLogs.mutateAsync();
      message(result.removed_files > 0
        ? t("已清理 {count} 个历史日志文件，释放 {size}", {
            count: result.removed_files,
            size: formatBytes(result.removed_bytes),
          })
        : t("暂无可清理的历史日志（今日日志已保留）"));
    } catch (cause) {
      reportError(cause);
    }
  };

  const launchJob = async (kind: StorageJobKind) => {
    try {
      const job = await startJob.mutateAsync(kind);
      trackedJobsRef.current.add(job.job_id);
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

  const handleOpenDataDir = async () => {
    try {
      await openDataDir();
    } catch (cause) {
      reportError(cause);
    }
  };

  const confirmExportArchive = async () => {
    try {
      setExportingArchive(true);
      await downloadPortableArchive(exportIncludeConversations);
      setExportModalOpen(false);
      message(exportIncludeConversations
        ? t("已导出完整便携归档（不含密钥）")
        : t("已导出配置与模型归档（不含密钥）"));
    } catch (cause) {
      reportError(cause);
    } finally {
      setExportingArchive(false);
    }
  };

  const confirmImportArchive = async () => {
    if (!importFile) return;
    try {
      const result = await importArchive.mutateAsync({ file: importFile, overwrite: importOverwrite });
      setImportModalOpen(false);
      setImportFile(null);
      if (archiveInputRef.current) archiveInputRef.current.value = "";
      if (result.warnings.length > 0) {
        setImportReport(result);
      } else {
        const base = t("归档导入完成：模型 {models}，对话 {conversations}", {
          models: result.models_imported,
          conversations: result.conversations_imported,
        });
        const detail = result.credential_required_count > 0
          ? `${base} · ${t("有 {count} 项凭据需重新填写", { count: result.credential_required_count })}`
          : base;
        message(detail, { duration: 6000 });
      }
    } catch (cause) {
      reportError(cause);
    }
  };

  const togglePin = async (conversationId: string, pinned: boolean) => {
    try {
      await pinConversation.mutateAsync({ conversationId, pinned });
      if (pinned) {
        setSelectedIds((prev) => {
          if (!prev.has(conversationId)) return prev;
          const next = new Set(prev);
          next.delete(conversationId);
          return next;
        });
      }
      message(pinned ? t("已置顶保护该对话") : t("已取消对话置顶保护"));
    } catch (cause) {
      reportError(cause);
    }
  };

  const toggleSelect = (conversationId: string, checked: boolean) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (checked) next.add(conversationId);
      else next.delete(conversationId);
      return next;
    });
  };

  const toggleSelectAllVisible = (checked: boolean) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      for (const item of selectableItems) {
        if (checked) next.add(item.conversation_id);
        else next.delete(item.conversation_id);
      }
      return next;
    });
  };

  const confirmPruneConversations = async () => {
    if (!pendingPrune || pendingPrune.ids.length === 0) return;
    const { ids, mode } = pendingPrune;
    try {
      const res = await pruneStorage.mutateAsync({ conversationIds: ids, mode });
      const targetDisp = mode === "delete" ? "deleted" : "truncated";
      const doneCount = res.outcomes.filter((item) => item.disposition === targetDisp).length;
      setSelectedIds((prev) => {
        const next = new Set(prev);
        for (const id of ids) next.delete(id);
        return next;
      });
      if (mode === "delete" && previewConvId && ids.includes(previewConvId)) {
        setPreviewConvId(null);
      }
      setPendingPrune(null);
      if (mode === "delete") {
        if (ids.length === 1) {
          message(doneCount === 1
            ? t("对话已删除")
            : t("无法删除该对话（可能正在运行或存在挂起工具回合）"));
        } else {
          message(t("已删除 {deleted} / {total} 个对话", { deleted: doneCount, total: ids.length }));
        }
      } else {
        const removedMsgs = res.outcomes.reduce((sum, item) => sum + item.removed_messages, 0);
        message(doneCount > 0
          ? t("历史瘦身完成：已处理 {count} 个对话，清理 {messages} 条早期消息", {
              count: doneCount,
              messages: removedMsgs,
            })
          : t("所选对话无需瘦身或当前无法处理"));
      }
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

  const globalAssetCards = (
    <>
      <div className={styles.card}>
        <div className={styles.cardHead}>
          <span className={styles.label}>{t("本地 AI 模型")}</span>
          {onNavigateSection && (
            <Button variant="link" size="small" onClick={() => onNavigateSection("privacy")}>
              {t("管理")}
            </Button>
          )}
        </div>
        <strong>{formatBytes(localModelsBytes)}</strong>
      </div>
      <div className={styles.card}>
        <div className={styles.cardHead}>
          <span className={styles.label}>{t("插件与运行时")}</span>
          <Button variant="link" size="small" onClick={() => navigate("/plugins")}>
            {t("管理")}
          </Button>
        </div>
        <strong>{formatBytes(pluginsBytes)}</strong>
      </div>
      <div className={styles.card}>
        <div className={styles.cardHead}>
          <span className={styles.label}>{t("运行日志")}</span>
          <Button
            variant="link"
            size="small"
            disabled={logsBytes === 0 || clearLogs.isPending}
            onClick={() => void handleClearLogs()}
          >
            {clearLogs.isPending ? t("清理中…") : t("清理旧日志")}
          </Button>
        </div>
        <strong>{formatBytes(logsBytes)}</strong>
      </div>
    </>
  );

  const renderConversationRow = (conv: StorageConversation) => {
    const locked = conv.pinned || Boolean(conv.active_run_id);
    const title = conv.preview?.trim() || conv.conversation_id;
    const attachBytes = conv.attachment_bytes ?? 0;
    const combinedBytes = conv.payload_bytes + attachBytes;
    return (
      <div className={styles.convRow}>
        <input
          type="checkbox"
          aria-label={t("选择对话 {id}", { id: conv.conversation_id })}
          checked={selectedIds.has(conv.conversation_id)}
          disabled={locked}
          onChange={(event) => toggleSelect(conv.conversation_id, event.target.checked)}
        />
        <div className={styles.convMeta}>
          <div className={styles.convTitleRow}>
            <button
              type="button"
              className={styles.convTitleBtn}
              title={conv.conversation_id}
              onClick={() => setPreviewConvId(conv.conversation_id)}
            >
              {title}
            </button>
            {conv.workspace_name && (
              <span className={styles.tag}>{conv.workspace_name}</span>
            )}
          </div>
          <small className={styles.muted}>
            {t("{messages} 条消息 · {runs} 次运行 · {size} · 更新于 {time}", {
              messages: conv.message_count,
              runs: conv.run_count,
              size: formatBytes(combinedBytes),
              time: formatDate(conv.last_active_ms),
            })}
            {attachBytes > 0 ? ` · ${t("含附件 {size}", { size: formatBytes(attachBytes) })}` : ""}
            {conv.pinned ? ` · ${t("已置顶保护")}` : ""}
            {conv.active_run_id ? ` · ${t("运行中")}` : ""}
          </small>
        </div>
        <div className={styles.actions}>
          <Button size="small" onClick={() => setPreviewConvId(conv.conversation_id)}>
            {t("预览")}
          </Button>
          <Button
            size="small"
            disabled={pinConversation.isPending}
            onClick={() => void togglePin(conv.conversation_id, !conv.pinned)}
          >
            {conv.pinned ? t("取消置顶") : t("置顶保护")}
          </Button>
          {conv.message_count > 20 && (
            <Button
              size="small"
              disabled={locked || pruneStorage.isPending}
              onClick={() => setPendingPrune({ ids: [conv.conversation_id], mode: "truncate" })}
            >
              {t("瘦身")}
            </Button>
          )}
          <Button
            size="small"
            disabled={locked || pruneStorage.isPending}
            onClick={() => setPendingPrune({ ids: [conv.conversation_id], mode: "delete" })}
          >
            {t("删除")}
          </Button>
        </div>
      </div>
    );
  };

  return (
    <div className={settingsStyles.page}>
      <TitledCard
        title={t("存储总览与配额")}
        action={
          <div className={styles.actions}>
            <Button variant="link" size="small" onClick={() => void handleOpenDataDir()}>
              {t("打开数据目录")}
            </Button>
            {quota && (
              isLiteMode
                ? <StatusBadge tone="info">{t("轻量内存模式")}</StatusBadge>
                : <StatusBadge tone={quotaTone}>{quotaLevelLabel(quota.level)}</StatusBadge>
            )}
          </div>
        }
      >
        {quotaQuery.isError ? (
          <div className={styles.section}>
            <div className={styles.rowBetween}>
              <span className={styles.muted}>
                {t("读取存储占用失败：{error}", {
                  error: quotaQuery.error instanceof Error ? quotaQuery.error.message : String(quotaQuery.error),
                })}
              </span>
              <Button size="small" onClick={() => void quotaQuery.refetch()}>
                {t("重试")}
              </Button>
            </div>
          </div>
        ) : isLiteMode ? (
          <div className={styles.section}>
            <div className={styles.rowBetween}>
              <span className={styles.quotaValue}>{t("当前运行于轻量内存模式")}</span>
              {onNavigateSection && (
                <Button variant="link" size="small" onClick={() => onNavigateSection("advanced")}>
                  {t("切换运行模式")}
                </Button>
              )}
            </div>
            <small className={styles.muted}>
              {t("对话记录与调用追踪仅保存在内存中，重启后自动清空，不适用磁盘运行时配额；下方为本机实际占用的全局资产。")}
            </small>
            <div className={styles.grid}>
              {globalAssetCards}
              <div className={styles.card}>
                <span className={styles.label}>{t("配置数据库")}</span>
                <strong>{formatBytes(configBytes)}</strong>
              </div>
            </div>
          </div>
        ) : (
          <>
            <div className={styles.section}>
              <div className={styles.rowBetween}>
                <span className={styles.quotaValue}>
                  {quota
                    ? `${formatBytes(quota.used_bytes)} / ${formatBytes(quota.limit_bytes)} (${usagePercent}%)`
                    : t("正在计算存储占用…")}
                </span>
                <div className={styles.actions}>
                  {quota && quota.used_bytes > quota.limit_bytes && (
                    <small role="status">
                      {t("已超出配额 {size}", { size: formatBytes(quota.used_bytes - quota.limit_bytes) })}
                    </small>
                  )}
                  {reclaimableBytes > 0 && (
                    <small className={styles.muted}>
                      {t("预计可回收：{size}", { size: formatBytes(reclaimableBytes) })}
                    </small>
                  )}
                  {quota?.free_bytes != null && (
                    <small className={styles.muted}>
                      {t("磁盘可用：{size}", { size: formatBytes(quota.free_bytes) })}
                    </small>
                  )}
                </div>
              </div>
              <div
                className={styles.barTrack}
                role="progressbar"
                aria-valuenow={Math.min(100, usagePercent)}
                aria-valuetext={`${usagePercent}%`}
                aria-valuemin={0}
                aria-valuemax={100}
              >
                {segments.db > 0 && (
                  <div
                    className={`${styles.seg} ${quota?.level === "critical" ? styles.segCrit : styles.segDb}`}
                    style={{ width: `${segments.db}%` }}
                    title={`${t("运行时数据库")}：${formatBytes(quota?.database_bytes ?? 0)}`}
                  />
                )}
                {segments.obj > 0 && (
                  <div
                    className={`${styles.seg} ${styles.segObj}`}
                    style={{ width: `${segments.obj}%` }}
                    title={`${t("CAS 对象附件")}：${formatBytes(quota?.object_bytes ?? 0)}`}
                  />
                )}
                {segments.cache > 0 && (
                  <div
                    className={`${styles.seg} ${styles.segCache}`}
                    style={{ width: `${segments.cache}%` }}
                    title={`${t("可再生缓存")}：${formatBytes(quota?.cache_bytes ?? 0)}`}
                  />
                )}
              </div>
              {quota && quota.used_bytes > quota.limit_bytes && (
                <div className={styles.rowBetween}>
                  <small className={styles.muted}>
                    {report?.auto_vacuum === 0 && report.freelist_count > 0
                      ? t("数据库有 {size} 空闲页。整理可缩小文件，期间可能暂时无法写入。", {
                          size: formatBytes(report.freelist_count * report.page_size),
                        })
                      : t("如果自动清理后仍超额，请检查下方的对话占用或调高配额。")}
                  </small>
                  {report?.auto_vacuum === 0 && report.freelist_count > 0 && (
                    <Button size="small" disabled={startJob.isPending || activeJobs.length > 0} onClick={() => void launchJob("maintain")}>
                      {t("整理空闲页")}
                    </Button>
                  )}
                </div>
              )}
              {quota && (
                <>
                  <div className={styles.grid}>
                    <div className={styles.card}>
                      <span className={styles.label}>
                        <span className={`${styles.dot} ${styles.segDb}`} aria-hidden="true" />
                        {t("运行时数据库")}
                      </span>
                      <strong>{formatBytes(quota.database_bytes)}</strong>
                    </div>
                    <div className={styles.card}>
                      <span className={styles.label}>
                        <span className={`${styles.dot} ${styles.segObj}`} aria-hidden="true" />
                        {t("CAS 对象附件")}
                      </span>
                      <strong>{formatBytes(quota.object_bytes)}</strong>
                    </div>
                    <div className={styles.card}>
                      <span className={styles.label}>
                        <span className={`${styles.dot} ${styles.segCache}`} aria-hidden="true" />
                        {t("可再生缓存")}
                      </span>
                      <strong>{formatBytes(quota.cache_bytes)}</strong>
                    </div>
                    {globalAssetCards}
                  </div>
                  <small className={styles.muted}>
                    {t("建议配额：{suggested} · 配置数据库：{config} · 本地 AI 模型、插件与日志不计入运行时配额上限。", {
                      suggested: formatBytes(quota.suggested_limit_bytes),
                      config: formatBytes(configBytes),
                    })}
                  </small>
                </>
              )}
            </div>
            <div className={styles.divider}>
              <SettingRow
                title={<strong>{t("运行时存储配额（GiB）")}</strong>}
                description={t("每分钟检查一次。达到 90% 时回收缓存、无引用对象和数据库空闲页。超额时按时间从旧到新清理已结束调用的请求和响应正文。若仍超额，将暂停记录新调用的详细内容，保留对话、调用摘要和正在执行的任务。")}
                stackOnNarrow
                control={
                  <div className={styles.actions}>
                    <TextInput
                      className={styles.quotaInput}
                      type="number"
                      min={0.1}
                      max={1024}
                      step={0.1}
                      placeholder={quota ? String(Math.round((quota.limit_bytes / GIB) * 10) / 10) : "4"}
                      aria-label={t("配额上限（GiB）")}
                      value={quotaGiBDraft}
                      onChange={(event) => setQuotaGiBDraft(event.target.value)}
                    />
                    <Button
                      size="small"
                      variant="primary"
                      disabled={!quotaGiBDraft || updateQuota.isPending}
                      onClick={() => void saveQuota()}
                    >
                      {t("保存配额")}
                    </Button>
                  </div>
                }
              />
            </div>
          </>
        )}
      </TitledCard>

      <TitledCard title={t("清理与数据迁移")}>
        {activeJobs.map((job) => (
          <div key={job.job_id} className={styles.jobBanner}>
            <div className={styles.rowBetween}>
              <small className={styles.muted}>
                <strong>{jobKindLabel(job.kind)}</strong> · {jobStageLabel(job.summary)} ({job.progress_percent}%)
              </small>
              <Button
                size="small"
                disabled={cancelJob.isPending}
                onClick={() => void cancelJob.mutateAsync(job.job_id).catch(reportError)}
              >
                {t("取消")}
              </Button>
            </div>
            <div className={styles.barTrack}>
              <div className={`${styles.seg} ${styles.segDb}`} style={{ width: `${Math.max(8, job.progress_percent)}%` }} />
            </div>
          </div>
        ))}

        <SettingRow
          title={<strong>{t("一键安全清理")}</strong>}
          description={reclaimableBytes > 0
            ? t("后台回收过期缓存、超 7 天调用明细、超 14 天日志、无引用对象与空闲页（当前预计可回收 {size}）。", { size: formatBytes(reclaimableBytes) })
            : t("后台回收过期缓存、超 7 天调用明细、超 14 天日志、无引用对象与空闲页；关闭窗口后仍会继续完成。")}
          control={
            <Button
              size="small"
              variant="primary"
              disabled={startJob.isPending || cleanupRunning}
              onClick={() => void launchJob("cleanup")}
            >
              {cleanupRunning ? t("清理中…") : t("运行安全清理")}
            </Button>
          }
        />

        <SettingRow
          title={<strong>{t("自动清理过期对话")}</strong>}
          description={t("仅清理超过保留期、未置顶且未处于运行中的对话历史。")}
          control={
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
          }
        />

        {retention?.enabled && (
          <SettingRow
            title={<strong>{t("未置顶对话保留天数")}</strong>}
            description={t("置顶对话不受此限制。")}
            control={
              <div className={styles.selectWrap}>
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
            }
          />
        )}

        <SettingRow
          title={<strong>{t("调用统计记录")}</strong>}
          description={stats
            ? (statsDetailBytes > 0
                ? t("调用记录 {calls} 条 · 追踪记录 {traces} 条 · 详细负载约 {size}（通常保留 7 天，超额时可提前清理调用正文，保留 Token 统计）", {
                    calls: stats.call_count,
                    traces: stats.trace_count,
                    size: formatBytes(statsDetailBytes),
                  })
                : t("调用记录 {calls} 条 · 追踪记录 {traces} 条", {
                    calls: stats.call_count,
                    traces: stats.trace_count,
                  }))
            : t("计算中…")}
          control={
            <Button size="small" onClick={() => { setClearScope("details"); setConfirmClearStats(true); }}>
              {t("清理调用记录")}
            </Button>
          }
        />

        <SettingRow
          title={<strong data-focus="archive">{t("便携归档导出与导入")}</strong>}
          description={t("支持仅导出模型与配置（轻量推荐）或含对话附件的完整迁移包，严禁导出任何 API Key 或密码。")}
          stackOnNarrow
          control={
            <div className={styles.actions}>
              <Button size="small" onClick={() => { setExportIncludeConversations(false); setExportModalOpen(true); }}>
                {t("导出便携归档")}
              </Button>
              <Button size="small" onClick={() => { setImportOverwrite(false); setImportFile(null); setImportModalOpen(true); }}>
                {t("导入便携归档")}
              </Button>
            </div>
          }
        />
      </TitledCard>

      <TitledCard
        title={t("对话历史管理")}
        action={
          <div className={styles.actions}>
            {totalConversationCount > 0 && (
              <small className={styles.muted}>
                {t("共 {count} 个对话 · 合计 {size}", {
                  count: totalConversationCount,
                  size: formatBytes(totalConversationBytes),
                })}
              </small>
            )}
            <Button variant="link" size="small" onClick={() => navigate("/calls")}>
              {t("查看调用记录")}
            </Button>
          </div>
        }
      >
        <div className={styles.toolbar}>
          <TextInput
            className={styles.searchInput}
            placeholder={t("搜索对话提问、工作区或 ID…")}
            aria-label={t("搜索对话")}
            value={searchDraft}
            onChange={(event) => setSearchDraft(event.target.value)}
          />
          <SegmentedGroup ariaLabel={t("对话筛选")}>
            <button type="button" aria-pressed={filter === "all"} onClick={() => { setFilter("all"); setConvLimit(CONV_PAGE_STEP); }}>
              {t("全部")}
            </button>
            <button type="button" aria-pressed={filter === "unpinned"} onClick={() => { setFilter("unpinned"); setConvLimit(CONV_PAGE_STEP); }}>
              {t("未置顶")}
            </button>
            <button type="button" aria-pressed={filter === "pinned"} onClick={() => { setFilter("pinned"); setConvLimit(CONV_PAGE_STEP); }}>
              {t("已置顶")}
            </button>
            <button type="button" aria-pressed={filter === "stale30d"} onClick={() => { setFilter("stale30d"); setConvLimit(CONV_PAGE_STEP); }}>
              {t("30天未活跃")}
            </button>
          </SegmentedGroup>
          <SegmentedGroup ariaLabel={t("对话排序")}>
            <button type="button" aria-pressed={sort === "size_desc"} onClick={() => setSort("size_desc")}>
              {t("按占用大小")}
            </button>
            <button type="button" aria-pressed={sort === "updated_desc"} onClick={() => setSort("updated_desc")}>
              {t("按最近活跃")}
            </button>
          </SegmentedGroup>
        </div>

        <div className={styles.bulkBar}>
          <div className={styles.actions}>
            {selectableItems.length > 0 && (
              <Checkbox
                label={t("全选当前列表")}
                checked={allVisibleSelected}
                onChange={toggleSelectAllVisible}
              />
            )}
            <small className={styles.muted}>
              {selectedSummary.count > 0
                ? t("已选 {count} 项 · 约 {size}", {
                    count: selectedSummary.count,
                    size: formatBytes(selectedSummary.bytes),
                  })
                : t("仅管理 Cursor Agent 本地会话；Codex / Claude Code 记录请前往「调用记录」。")}
            </small>
          </div>
          {selectedSummary.count > 0 && (
            <div className={styles.actions}>
              <Button size="small" onClick={() => setSelectedIds(new Set())}>{t("取消选择")}</Button>
              {selectedSummary.truncatableIds.length > 0 && (
                <Button
                  size="small"
                  disabled={pruneStorage.isPending}
                  onClick={() => setPendingPrune({ ids: selectedSummary.truncatableIds, mode: "truncate" })}
                >
                  {t("批量瘦身")}
                </Button>
              )}
              <Button
                size="small"
                variant="danger"
                disabled={pruneStorage.isPending}
                onClick={() => setPendingPrune({ ids: selectedSummary.deletableIds, mode: "delete" })}
              >
                {t("批量删除")}
              </Button>
            </div>
          )}
        </div>

        <VirtualList
          items={conversations}
          itemKey="conversation_id"
          className={styles.convList}
          estimatedItemHeight={CONV_ROW_HEIGHT}
          style={conversations.length > 0
            ? { height: Math.min(conversations.length * CONV_ROW_HEIGHT, 440) }
            : undefined}
          empty={
            <div className={`${styles.empty} ${styles.muted}`}>
              {totalConversationCount === 0 ? t("暂无本地对话记录。") : t("没有匹配的对话记录。")}
            </div>
          }
        >
          {(conv) => renderConversationRow(conv)}
        </VirtualList>

        {conversationList?.has_more && (
          <div className={styles.listFooter}>
            <Button
              size="small"
              disabled={conversationsQuery.isFetching}
              onClick={() => setConvLimit((prev) => prev + CONV_PAGE_STEP)}
            >
              {t("加载更多（已显示 {shown} / {total}）", {
                shown: conversations.length,
                total: filteredConversationCount,
              })}
            </Button>
          </div>
        )}
      </TitledCard>

      <div data-expert-only className={settingsStyles.page}>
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
            <div className={styles.section}>
              <div className={styles.grid}>
                <div className={styles.card}>
                  <span className={styles.label}>{t("主库 / WAL / SHM")}</span>
                  <strong>{`${formatBytes(report.database_bytes)} / ${formatBytes(report.wal_bytes)} / ${formatBytes(report.shm_bytes)}`}</strong>
                </div>
                <div className={styles.card}>
                  <span className={styles.label}>{t("可回收空闲页")}</span>
                  <strong>{formatBytes(report.freelist_count * report.page_size)}</strong>
                </div>
                <div className={styles.card}>
                  <span className={styles.label}>Auto Vacuum</span>
                  <strong>{report.auto_vacuum === 2 ? "Incremental" : report.auto_vacuum === 1 ? "Full" : "None"}</strong>
                </div>
              </div>
            </div>
          )}
          <div className={report ? styles.divider : undefined}>
            <SettingRow
              title={<strong>{t("按表空间分布")}</strong>}
              description={t("按需扫描 SQLite dbstat；大型数据库超出页预算时会自动跳过。")}
              control={
                <Button size="small" disabled={loadingTables} onClick={() => void loadTables()}>
                  {loadingTables ? t("计算中…") : t("计算表占用")}
                </Button>
              }
            />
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
          <div className={styles.divider}>
            <SettingRow
              title={<strong>{t("重置运行时存储")}</strong>}
              description={t("下次启动时原子移走 runtime 目录并新建空库；配置库、模型、凭据与插件保持不变。")}
              control={
                <Button size="small" onClick={() => setConfirmReset(true)}>{t("计划重置运行时")}</Button>
              }
            />
          </div>
        </TitledCard>

        <TitledCard title={t("后台存储任务（专家）")}>
          {jobs.length === 0 ? (
            <div className={`${styles.empty} ${styles.muted}`}>{t("暂无存储任务记录。")}</div>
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
            <div className={`${styles.empty} ${styles.muted}`}>{t("暂无清理审计事件。")}</div>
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

      <ConversationPreviewModal
        conversationId={previewConvId}
        busy={pinConversation.isPending || pruneStorage.isPending}
        onClose={() => setPreviewConvId(null)}
        onTogglePin={(id, pinned) => void togglePin(id, pinned)}
        onTruncate={(id) => setPendingPrune({ ids: [id], mode: "truncate" })}
        onDelete={(id) => setPendingPrune({ ids: [id], mode: "delete" })}
        onExportMarkdown={(id) => void downloadConversationMarkdown(id).catch(reportError)}
      />

      <Modal
        open={exportModalOpen}
        compact
        title={t("导出便携归档")}
        busy={exportingArchive}
        closeLabel={t("取消")}
        submitLabel={exportingArchive ? t("正在导出…") : t("开始导出")}
        onClose={() => setExportModalOpen(false)}
        onSubmit={() => void confirmExportArchive()}
      >
        <div className={styles.modalStack}>
          <SegmentedGroup ariaLabel={t("导出范围")}>
            <button
              type="button"
              aria-pressed={!exportIncludeConversations}
              onClick={() => setExportIncludeConversations(false)}
            >
              {t("仅配置与模型（推荐）")}
            </button>
            <button
              type="button"
              aria-pressed={exportIncludeConversations}
              onClick={() => setExportIncludeConversations(true)}
            >
              {t("完整导出（含对话）")}
            </button>
          </SegmentedGroup>
          <small className={styles.muted}>
            {exportIncludeConversations
              ? t("将打包全部模型、客户端配置、对话历史与图片附件；大体积数据库导出耗时较长且单包导入上限为 128 MiB。不含任何 API Key 或密码。")
              : t("仅导出非密模型清单、供应商设置、客户端接管偏好、隐私脱敏与系统配置（通常不足 100 KB），适合跨机迁移。不含任何 API Key 或密码。")}
          </small>
        </div>
      </Modal>

      <Modal
        open={importModalOpen}
        compact
        title={t("导入便携归档")}
        busy={importArchive.isPending}
        closeLabel={t("取消")}
        submitLabel={importArchive.isPending ? t("正在导入…") : t("开始导入")}
        submitDisabled={!importFile}
        onClose={() => setImportModalOpen(false)}
        onSubmit={() => void confirmImportArchive()}
      >
        <div className={styles.modalStack}>
          <div className={styles.rowBetween}>
            <small className={styles.muted}>
              {importFile ? `${importFile.name} (${formatBytes(importFile.size)})` : t("尚未选择 .zip 归档文件")}
            </small>
            <Button size="small" onClick={() => archiveInputRef.current?.click()}>
              {t("选择文件")}
            </Button>
            <input
              ref={archiveInputRef}
              className={styles.hiddenInput}
              type="file"
              accept=".zip,application/zip"
              onChange={(event) => setImportFile(event.target.files?.[0] ?? null)}
            />
          </div>
          <Checkbox
            label={t("覆盖已存在的同名模型与对话")}
            checked={importOverwrite}
            onChange={setImportOverwrite}
          />
          <small className={styles.muted}>
            {t("归档不包含任何密钥，导入后需在「供应商」「API 服务」及「网络与端口」中重新填写密钥或代理密码。")}
          </small>
        </div>
      </Modal>

      <Modal
        open={importReport !== null}
        compact
        title={t("归档导入完成")}
        closeLabel={t("知道了")}
        onClose={() => setImportReport(null)}
      >
        {importReport && (
          <div className={styles.modalStack}>
            <small className={styles.muted}>
              {t("模型导入 {models}（跳过 {skipped}）· 对话导入 {conversations} · 附件导入 {attachments}", {
                models: importReport.models_imported,
                skipped: importReport.models_skipped,
                conversations: importReport.conversations_imported,
                attachments: importReport.attachments_imported,
              })}
            </small>
            {importReport.credential_required_count > 0 && (
              <small className={styles.muted}>
                {t("有 {count} 项凭据需重新填写", { count: importReport.credential_required_count })}
              </small>
            )}
            <div className={styles.previewList}>
              {importReport.warnings.map((warning, idx) => (
                <div key={idx} className={styles.previewMsg}>
                  <small className={styles.muted}>{warning}</small>
                </div>
              ))}
            </div>
          </div>
        )}
      </Modal>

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
        open={pendingPrune !== null}
        title={pendingPrune?.mode === "truncate"
          ? (pendingPrune.ids.length > 1
              ? t("确定对已选的 {count} 个对话执行历史瘦身吗？", { count: pendingPrune.ids.length })
              : t("确定对该对话执行历史瘦身吗？"))
          : (pendingPrune && pendingPrune.ids.length > 1
              ? t("确定删除已选的 {count} 个对话吗？", { count: pendingPrune.ids.length })
              : t("确定删除该对话吗？"))}
        busy={pruneStorage.isPending}
        cancelLabel={t("取消")}
        confirmLabel={pendingPrune?.mode === "truncate" ? t("确认瘦身") : t("确认删除")}
        onCancel={() => setPendingPrune(null)}
        onConfirm={() => void confirmPruneConversations()}
      >
        <p>
          {pendingPrune?.mode === "truncate"
            ? t("将保留最近 20 条消息，清理更早的历史消息与无引用附件，并立即回收数据库空闲页。")
            : t("删除后将清除该对话的消息历史、关联附件与运行记录，无法恢复；已置顶或运行中的对话会自动跳过。")}
        </p>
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
            message(clearScope === "all" ? t("全部统计数据已清理") : t("详细记录已清理，空闲页已回收"));
          }).catch(reportError);
        }}
      >
        <Select
          value={clearScope}
          ariaLabel={t("清理范围")}
          options={[
            { value: "details", label: t("仅清理详细记录（保留 Token 统计）") },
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
