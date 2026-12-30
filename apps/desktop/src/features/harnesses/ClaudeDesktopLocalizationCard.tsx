import { useEffect, useState } from "react";
import type {
  ClaudeDesktopLocalizationLanguage,
  ClaudeDesktopLocalizationPhase,
  ClaudeDesktopLocalizationStatus,
  ClaudeDesktopLocalizationUpdate,
} from "../../api/generated";
import {
  useClaudeDesktopLocalization,
  useCheckClaudeDesktopLocalizationUpdate,
  useInstallClaudeDesktopLocalization,
  useRestoreClaudeDesktopLocalization,
} from "../../api/harness";
import { Button } from "../../ui/Button";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import { Icon } from "../../ui/Icon";
import { Select, type SelectOption } from "../../ui/Select";
import { TitledCard } from "../../ui/TitledCard";
import { chevronDownIcon, informationOutlineIcon } from "../../ui/icons";
import { useMessage } from "../../ui/message";
import styles from "./HarnessPage.module.scss";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

function phaseText(phase: ClaudeDesktopLocalizationPhase): string {
  switch (phase) {
    case "downloading":
      return t("正在下载语言包…");
    case "extracting":
      return t("正在校验并解压语言包…");
    case "patching":
      return t("正在应用中文补丁并重签…");
    case "restoring":
      return t("正在从备份还原官方英文版…");
    case "verifying":
      return t("正在校验安装状态…");
    case "completed":
      return t("已完成");
    case "failed":
      return t("执行失败");
  }
}

function statusSummary(status: ClaudeDesktopLocalizationStatus): {
  label: string;
  className: string;
} {
  switch (status.state) {
    case "running":
      return {
        label: status.job ? phaseText(status.job.phase) : t("处理中…"),
        className: styles.statusWarning,
      };
    case "applied": {
      const version = status.applied_patch_version ? ` · v${status.applied_patch_version}` : "";
      const lang = status.applied_language ?? "zh-CN";
      return {
        label: t("已汉化（{lang}{version}）", { lang, version }),
        className: styles.statusSuccess,
      };
    }
    case "outdated":
      return {
        label: t("Claude Desktop 已更新，需重新汉化"),
        className: styles.statusWarning,
      };
    case "not_installed":
      return {
        label: t("未检测到 Claude Desktop"),
        className: styles.statusWarning,
      };
    case "unsupported":
      return {
        label: t("当前平台暂不支持"),
        className: styles.statusWarning,
      };
    case "not_applied":
      return {
        label: t("未汉化"),
        className: styles.codePath,
      };
  }
}

let lastSeenFinishedAt: number | null = null;
let awaitingJobNotification = false;

export function resetClaudeDesktopLocalizationNoticeState() {
  lastSeenFinishedAt = null;
  awaitingJobNotification = false;
}

export function ClaudeDesktopLocalizationCard({
  onRestarted,
}: {
  onRestarted?: () => void;
} = {}) {
  const query = useClaudeDesktopLocalization();
  const check = useCheckClaudeDesktopLocalizationUpdate();
  const install = useInstallClaudeDesktopLocalization();
  const restore = useRestoreClaudeDesktopLocalization();
  const message = useMessage();

  const status = query.data ?? null;
  const [language, setLanguage] = useState<ClaudeDesktopLocalizationLanguage>("zh-CN");
  type Confirmation = "install" | "restore" | ClaudeDesktopLocalizationUpdate;
  const [confirmation, setConfirmation] = useState<Confirmation | null>(null);
  const update = confirmation && typeof confirmation === "object" ? confirmation : null;

  useEffect(() => {
    if (status?.applied_language) {
      setLanguage(status.applied_language);
    }
  }, [status?.applied_language]);

  useEffect(() => {
    const job = status?.job;
    if (!job) return;
    if (job.running) {
      awaitingJobNotification = true;
      return;
    }
    if (!job.finished_at_ms) return;
    if (lastSeenFinishedAt === job.finished_at_ms) return;
    lastSeenFinishedAt = job.finished_at_ms;
    if (!awaitingJobNotification) return;
    awaitingJobNotification = false;
    if (job.phase === "completed") {
      onRestarted?.();
      message(
        job.action === "restore"
          ? t("Claude Desktop 已还原为官方英文版")
          : t("Claude Desktop 汉化已完成并已重启"),
      );
    } else if (job.phase === "failed" && job.error) {
      message(t("Claude Desktop 汉化操作失败：{error}", { error: job.error }), { duration: 6000 });
    }
  }, [message, onRestarted, status?.job]);

  const languageOptions: SelectOption[] = [
    { value: "zh-CN", label: t("简体中文（zh-CN）") },
    { value: "zh-TW", label: t("繁體中文（台灣 · zh-TW）") },
    { value: "zh-HK", label: t("繁體中文（香港 · zh-HK）") },
  ];

  const running = Boolean(status?.state === "running" || status?.job?.running);
  const busy = running || check.isPending || install.isPending || restore.isPending;
  const canInstall = Boolean(status?.supported && status.installed && !busy);
  const canRestore = Boolean(status?.supported && status.installed && !busy && (status.state === "applied" || status.has_backup));
  const summary = status ? statusSummary(status) : null;

  const checkUpdate = async () => {
    try {
      const result = await check.mutateAsync();
      if (result.update_available) {
        setConfirmation(result);
      } else {
        message(t("当前汉化包 v{version}，暂无更新", { version: result.current_version }));
      }
    } catch (cause) {
      message(t("检查汉化更新失败：{error}", { error: errorText(cause) }), { duration: 5000 });
    }
  };

  const triggerAction = async () => {
    if (!confirmation || busy) return;
    setConfirmation(null);
    if (status?.job && !status.job.running && status.job.finished_at_ms) {
      lastSeenFinishedAt = status.job.finished_at_ms;
    }
    awaitingJobNotification = true;
    try {
      if (confirmation === "restore") {
        await restore.mutateAsync();
      } else {
        await install.mutateAsync({
          language: update ? status?.applied_language ?? language : language,
          ...(update && { update_version: update.latest_version }),
          allow_take_ownership: false,
        });
      }
    } catch (cause) {
      awaitingJobNotification = false;
      message(errorText(cause), { duration: 5000 });
    }
  };

  return (
    <>
      <TitledCard
        title={t("界面汉化")}
        action={(
          <div className={styles.cardActions}>
            {canRestore && (
              <Button
                size="small"
                variant="ghost"
                disabled={busy}
                onClick={() => setConfirmation("restore")}
              >
                {t("还原英文")}
              </Button>
            )}
            {status?.state === "applied" && (
              <Button
                size="small"
                variant="ghost"
                disabled={!canInstall}
                onClick={() => void checkUpdate()}
              >
                {check.isPending ? t("正在检查…") : t("检查更新")}
              </Button>
            )}
            <Button
              size="small"
              variant="primary"
              disabled={!canInstall || (status?.state === "applied" && language === status.applied_language)}
              onClick={() => setConfirmation("install")}
            >
              {running
                ? t("处理中…")
                : status?.state === "outdated"
                  ? t("重新汉化")
                  : status?.state === "applied"
                    ? t("应用语言")
                    : t("安装汉化")}
            </Button>
          </div>
        )}
      >
        <div className={styles.cardBody}>
          <div className={styles.row}>
            <div className={styles.rowLabel}>
              <strong>{t("汉化状态")}</strong>
              <small>
                {status?.app_version
                  ? t("检测到 Claude Desktop {version} · 语言包来源：{repo}", {
                      version: status.app_version,
                      repo: status.source_repo,
                    })
                  : t("按需下载开源语言包（{repo}），仅作用于第三方 API 模式界面", {
                      repo: status?.source_repo ?? "javaht/claude-desktop-zh-cn",
                    })}
              </small>
            </div>
            {summary && <span className={summary.className}>{summary.label}</span>}
          </div>

          <div className={styles.row}>
            <div className={styles.rowLabel}>
              <strong>{t("目标语言")}</strong>
              <small>{t("安装前会自动备份原版应用，随时可一键还原官方英文版")}</small>
            </div>
            <div className={styles.rowControl}>
              <Select
                ariaLabel={t("选择 Claude Desktop 汉化语言")}
                value={language}
                options={languageOptions}
                disabled={busy}
                onChange={(next) => setLanguage(next as ClaudeDesktopLocalizationLanguage)}
              />
            </div>
          </div>

          {status?.job?.error && !running && (
            <p className={styles.errorAlert} role="alert">
              {status.job.error}
            </p>
          )}

          {status?.job && (status.job.logs?.length ?? 0) > 0 && (
            <details className={styles.modelDetails} open={running || status.job.phase === "failed"}>
              <summary>
                <Icon icon={informationOutlineIcon} size="1.15em" />
                {running
                  ? t("正在执行：{phase}（查看日志）", { phase: phaseText(status.job.phase) })
                  : t("最近一次汉化执行日志")}
                <Icon icon={chevronDownIcon} className={styles.detailsChevron} size="1.25em" />
              </summary>
              <div className={styles.detailsBody}>
                <pre className={styles.l10nLog}>{(status.job.logs ?? []).join("\n")}</pre>
              </div>
            </details>
          )}
        </div>
      </TitledCard>

      <ConfirmDialog
        id="claude-desktop-l10n-confirm"
        open={confirmation !== null}
        title={
          confirmation === "restore"
            ? t("还原 Claude Desktop 官方英文版")
            : update
              ? t("更新汉化包 v{current} → v{latest}", { current: update.current_version, latest: update.latest_version })
              : t("安装 Claude Desktop 汉化补丁")
        }
        cancelLabel={t("取消")}
        confirmLabel={confirmation === "restore" ? t("确认还原") : update ? t("确认更新") : t("开始汉化")}
        onCancel={() => setConfirmation(null)}
        onConfirm={() => void triggerAction()}
      >
        <p>
          {confirmation === "restore"
            ? t("将暂时退出 Claude Desktop，从自动备份恢复原始英文安装包并重新启动。")
            : t("将按需下载开源汉化包（javaht/claude-desktop-zh-cn），暂时退出 Claude Desktop，自动备份原版后写入中文资源并做本机重签，完成后重新启动。如目录需要管理员权限将弹出系统授权框。")}
        </p>
      </ConfirmDialog>
    </>
  );
}
