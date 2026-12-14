import { useEffect, useRef, useState } from "react";
import { controlApi } from "../../api/client";
import type { RunMode, RunModeSettings } from "../../api/generated";
import { downloadDiagnostics } from "../../api/harness";
import { Button } from "../../ui/Button";
import { Select } from "../../ui/Select";
import { TitledCard } from "../../ui/TitledCard";
import styles from "./RuntimeModeCard.module.scss";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

function runModeLabel(mode: RunMode) {
  return mode === "lite" ? t("轻量模式") : t("标准模式");
}

export function RuntimeModeCard() {
  const [mode, setMode] = useState<RunModeSettings | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [busyAction, setBusyAction] = useState<"mode" | "diagnostics" | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const busyRef = useRef(false);

  useEffect(() => {
    let disposed = false;
    setLoading(true);
    setLoadError(null);
    void controlApi.settingsRunModeGet()
      .then((next) => { if (!disposed) setMode(next); })
      .catch((cause) => { if (!disposed) setLoadError(errorText(cause)); })
      .finally(() => { if (!disposed) setLoading(false); });
    return () => { disposed = true; };
  }, []);

  const updateMode = async (nextMode: RunMode) => {
    if (busyRef.current || nextMode === mode?.run_mode) return;
    busyRef.current = true;
    setBusyAction("mode");
    setActionError(null);
    try {
      setMode(await controlApi.settingsRunModeUpdate({ run_mode: nextMode }));
    } catch (cause) {
      setActionError(errorText(cause));
    } finally {
      busyRef.current = false;
      setBusyAction(null);
    }
  };

  const exportDiagnostics = async () => {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusyAction("diagnostics");
    setActionError(null);
    try {
      await downloadDiagnostics();
    } catch (cause) {
      setActionError(errorText(cause));
    } finally {
      busyRef.current = false;
      setBusyAction(null);
    }
  };

  return (
    <TitledCard title={t("运行模式与诊断")}>
      <div className={styles.body}>
        <div className={styles.row}>
          <div className={styles.copy}>
            <strong>{t("运行模式")}</strong>
            <small>
              {t("轻量模式仅在内存中保存会话和调用记录，重启后清空；模型和设置仍持久保存。切回标准模式可再次查看原有磁盘历史。")}
            </small>
            {mode && <small>{t("当前运行：{mode}", { mode: runModeLabel(mode.active_run_mode) })}</small>}
            {mode?.restart_required && (
              <small className={styles.warning} role="status">
                {t("已保存为{mode}，请在方便时重启应用或服务后生效；当前运行不会中断。", {
                  mode: runModeLabel(mode.run_mode),
                })}
              </small>
            )}
            {loadError && <small className={styles.error} role="alert">{loadError}</small>}
          </div>
          <div className={styles.modeControl}>
            <Select
              value={mode?.run_mode ?? "standard"}
              disabled={loading || !mode || busyAction !== null}
              ariaLabel={t("保存的运行模式")}
              options={[
                { value: "standard", label: t("标准模式") },
                { value: "lite", label: t("轻量模式") },
              ]}
              onChange={(value) => void updateMode(value as RunMode)}
            />
          </div>
        </div>

        <div className={styles.row}>
          <div className={styles.copy}>
            <strong>{t("诊断包导出")}</strong>
            <small>{t("导出脱敏后的本地运行状态与启动日志，便于排查问题。")}</small>
          </div>
          <Button
            size="small"
            disabled={busyAction !== null}
            onClick={() => void exportDiagnostics()}
          >
            {busyAction === "diagnostics" ? t("正在导出…") : t("导出诊断包")}
          </Button>
        </div>

        {actionError && <small className={styles.error} role="alert">{actionError}</small>}
      </div>
    </TitledCard>
  );
}
