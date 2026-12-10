import { useEffect, useMemo, useRef, useState } from "react";
import { controlApi, copyTextToClipboard } from "../../api/client";
import { downloadDiagnostics } from "../../api/harness";
import type { Model } from "../../api/models";
import type {
  CaState,
  CursorCompatibility,
  CursorHarnessStatus,
  CursorSelfTestReport,
  LinuxCaTrustStatus,
  PluginDescriptor,
  RunMode,
  RunModeSettings,
} from "../../api/generated";
import { useI18n } from "../../i18n/store";
import { buildModelSelectOptions } from "../../shared/utils/modelOptions";
import { Button } from "../../ui/Button";
import { Checkbox } from "../../ui/Checkbox";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import { FormField } from "../../ui/FormControls";
import { Modal } from "../../ui/Modal";
import { ModelSelect } from "../../ui/ModelSelect";
import { Select } from "../../ui/Select";
import { TitledCard } from "../../ui/TitledCard";
import { useMessage } from "../../ui/message";
import { CursorAutoUpdateRow } from "../settings/CursorAutoUpdateRow";
import styles from "./CursorRuntimeSettings.module.scss";

type RuntimeState = {
  mode: RunModeSettings | null;
  trust: LinuxCaTrustStatus | null;
};

type RuntimeErrors = Partial<Record<keyof RuntimeState, string>>;

function useCursorRuntime(status: CursorHarnessStatus | null) {
  const [state, setState] = useState<RuntimeState>({ mode: null, trust: null });
  const [errors, setErrors] = useState<RuntimeErrors>({});
  const [loading, setLoading] = useState(true);
  const [revision, setRevision] = useState(0);
  const [busy, setBusy] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const busyRef = useRef(false);
  const linux = status?.platform === "linux";

  useEffect(() => {
    let disposed = false;
    setLoading(true);
    setErrors({});
    const load = async <K extends keyof RuntimeState>(key: K, request: () => Promise<RuntimeState[K]>) => {
      try {
        const value = await request();
        if (!disposed) setState((current) => ({ ...current, [key]: value }));
      } catch (cause) {
        if (!disposed) setErrors((current) => ({ ...current, [key]: errorText(cause) }));
      }
    };
    void Promise.all([
      load("mode", () => controlApi.settingsRunModeGet()),
      ...(linux ? [load("trust", () => controlApi.harnessLinuxCaStatus())] : []),
    ]).finally(() => { if (!disposed) setLoading(false); });
    return () => { disposed = true; };
  }, [linux, revision, status?.ca, status?.integration, status?.proxy_url]);

  const run = async (key: string, task: () => Promise<Partial<RuntimeState>>): Promise<boolean> => {
    if (busyRef.current) return false;
    busyRef.current = true;
    setBusy(key);
    setActionError(null);
    try {
      const next = await task();
      setState((current) => ({ ...current, ...next }));
      return true;
    } catch (cause) {
      setActionError(errorText(cause));
      return false;
    } finally {
      busyRef.current = false;
      setBusy(null);
    }
  };

  return { ...state, errors, loading, busy, actionError, run, refresh: () => setRevision((current) => current + 1) };
}

export function CursorRuntimeSettings({ status, models, plugins, busy, onRefresh }: {
  status: CursorHarnessStatus | null;
  models: readonly Model[];
  plugins: readonly PluginDescriptor[];
  busy: boolean;
  onRefresh: () => Promise<void>;
}) {
  const runtime = useCursorRuntime(status);
  const message = useMessage();
  const [selfTestOpen, setSelfTestOpen] = useState(false);
  const [reinstallCaOpen, setReinstallCaOpen] = useState(false);
  const [regenerateCa, setRegenerateCa] = useState(false);
  const [caCommand, setCaCommand] = useState<string | null>(null);
  const [caCopied, setCaCopied] = useState(false);
  const [removeTrustOpen, setRemoveTrustOpen] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const disabled = busy || runtime.loading || refreshing || runtime.busy !== null;

  useEffect(() => {
    if (caCommand === null) return;
    if (status?.ca === "ready") {
      setCaCommand(null);
      message(t("本地 CA 已安装并信任"));
    }
  }, [caCommand, message, status?.ca]);

  const refresh = () => {
    runtime.refresh();
    setRefreshing(true);
    void onRefresh().finally(() => setRefreshing(false));
  };
  const copyCaCommand = async () => {
    if (!caCommand) return;
    try {
      await copyTextToClipboard(caCommand);
      setCaCopied(true);
      message(t("安装命令已复制"));
      window.setTimeout(() => setCaCopied(false), 2000);
    } catch (cause) {
      message(errorText(cause));
    }
  };
  const reinstallCa = async (regenerate: boolean) => {
    let nextStatus: CursorHarnessStatus | null = null;
    if (await runtime.run("ca", async () => {
      nextStatus = await controlApi.harnessCursorReinstallCa({ regenerate });
      await onRefresh();
      return status?.platform === "linux"
        ? { trust: await controlApi.harnessLinuxCaStatus() }
        : {};
    })) {
      setReinstallCaOpen(false);
      setRegenerateCa(false);
      const result = nextStatus as CursorHarnessStatus | null;
      if (result?.ca === "ready") {
        setCaCommand(null);
        if (regenerate) {
          message(t("本地 CA 已重新生成并安装信任，请重启 Cursor 使新证书生效。"));
        } else if (result.platform === "linux") {
          message(t("用户 CA 配置已更新，请重启 Cursor。"));
        } else {
          message(t("本地 CA 已重新安装并信任"));
        }
        return;
      }
      if (result && result.platform !== "linux" && result.ca_install_command) {
        setCaCopied(false);
        setCaCommand(result.ca_install_command);
      }
    }
  };
  const removeLinuxTrust = async () => {
    if (await runtime.run("trust", async () => {
      await controlApi.harnessLinuxCaRemove();
      await onRefresh();
      return { trust: await controlApi.harnessLinuxCaStatus() };
    })) {
      setRemoveTrustOpen(false);
      message(t("用户 CA 配置已更新，请重启 Cursor。"));
    }
  };
  const mode = runtime.mode;
  const trust = runtime.trust;

  return <>
    <TitledCard title={t("运行与诊断")} action={<Button size="small" disabled={disabled} onClick={refresh}>{runtime.loading || refreshing ? t("刷新中…") : t("刷新状态")}</Button>}>
      <div className={styles.body}>
        <div className={styles.row}>
          <div className={styles.copy}>
            <strong>{status?.cursor_version ? t("Cursor 版本 {version}", { version: status.cursor_version }) : t("未检测到 Cursor 版本")}</strong>
            <small className={status?.compatibility === "older" || status?.compatibility === "newer" ? styles.warning : undefined}>{compatibilityLabel(status?.compatibility ?? "unknown")}</small>
          </div>
        </div>
        <CursorAutoUpdateRow className={styles.row} copyClassName={styles.copy} status={status} disabled={disabled} />
        <div className={styles.row}>
          <div className={styles.copy}>
            <strong>{t("运行模式")}</strong>
            <small>{t("轻量模式仅在内存中保存会话和调用记录，重启后清空；模型和设置仍持久保存。切回标准模式可再次查看原有磁盘历史。")}</small>
            {mode && <small>{t("当前运行：{mode}", { mode: runModeLabel(mode.active_run_mode) })}</small>}
            {mode?.restart_required && <small className={styles.warning} role="status">{t("已保存为{mode}，请在方便时重启应用或服务后生效；当前运行不会中断。", { mode: runModeLabel(mode.run_mode) })}</small>}
            {runtime.errors.mode && <small className={styles.error} role="alert">{runtime.errors.mode}</small>}
          </div>
          <div className={styles.modeControl}>
            <Select value={mode?.run_mode ?? "standard"} disabled={disabled || !mode} ariaLabel={t("保存的运行模式")} options={[
              { value: "standard", label: t("标准模式") },
              { value: "lite", label: t("轻量模式") },
            ]} onChange={(value) => {
              if (value !== mode?.run_mode) void runtime.run("mode", async () => ({ mode: await controlApi.settingsRunModeUpdate({ run_mode: value as RunMode }) }));
            }} />
          </div>
        </div>
        <div className={styles.row}>
          <div className={styles.copy}>
            <strong>{t("本地 CA 证书")}</strong>
            <small>
              {status?.platform === "linux"
                ? t("为当前用户配置 Cursor 的本地 CA，无需管理员权限；更改后需要重启 Cursor。")
                : t("用于本地 HTTPS 接管；可重新安装系统信任，证书缺失或损坏时会自动重建。")}
            </small>
            {status && (
              <small className={caStateClassName(status.ca)}>
                {caStateLabel(status.ca)}
              </small>
            )}
            {status?.platform === "linux" && trust && <>
              <small>{trust.authority_configured ? t("Cursor 用户证书配置已就绪") : t("尚未配置 Cursor 用户证书")}</small>
              {!trust.nss_available && <small>{t("未检测到 certutil；仍可通过 Cursor 用户配置使用证书。")}</small>}
              {trust.nss_available && !trust.nss_trusted && trust.authority_configured && <small>{t("NSS 可选信任未就绪；Cursor 将使用用户证书配置。")}</small>}
              {trust.argv_path && <code className={styles.path}>{trust.argv_path}</code>}
            </>}
            {status?.platform === "linux" && runtime.errors.trust && <small className={styles.error} role="alert">{runtime.errors.trust}</small>}
          </div>
          <div className={styles.actions}>
            <Button
              size="small"
              disabled={disabled || (status?.platform === "linux" && !trust?.supported)}
              onClick={() => {
                setRegenerateCa(false);
                setReinstallCaOpen(true);
              }}
            >
              {runtime.busy === "ca" ? t("正在安装…") : t("重新安装 CA")}
            </Button>
            {status?.platform === "linux" && (trust?.authority_configured || trust?.nss_trusted) && (
              <Button size="small" disabled={disabled} onClick={() => setRemoveTrustOpen(true)}>
                {t("移除用户 CA 配置")}
              </Button>
            )}
          </div>
        </div>
        <div className={styles.row}>
          <div className={styles.copy}>
            <strong>{t("连接诊断")}</strong>
            <small>{t("普通自检检查本地状态和连通性，不会发起付费模型生成。诊断包包含脱敏状态和启动日志。")}</small>
          </div>
          <div className={styles.actions}>
            <Button size="small" disabled={runtime.busy !== null} onClick={() => setSelfTestOpen(true)}>{t("运行自检")}</Button>
            <Button size="small" disabled={runtime.busy !== null} onClick={() => void runtime.run("diagnostics", async () => { await downloadDiagnostics(); return {}; })}>{runtime.busy === "diagnostics" ? t("正在导出…") : t("导出诊断包")}</Button>
          </div>
        </div>
        {runtime.actionError && <p className={styles.error} role="alert">{runtime.actionError}</p>}
      </div>
    </TitledCard>
    <CursorSelfTestDialog open={selfTestOpen} models={models} plugins={plugins} onClose={() => setSelfTestOpen(false)} />
    <ConfirmDialog
      open={reinstallCaOpen}
      title={t("重新安装本地 CA？")}
      busy={runtime.busy === "ca"}
      cancelLabel={t("取消")}
      confirmLabel={runtime.busy === "ca" ? t("正在安装…") : t("重新安装")}
      onCancel={() => {
        setReinstallCaOpen(false);
        setRegenerateCa(false);
      }}
      onConfirm={() => void reinstallCa(regenerateCa)}
    >
      <div className={styles.dialogBody}>
        <p>{t("默认保留现有本地 CA 证书并重新安装系统信任；若证书文件缺失或已损坏，将自动重新生成。")}</p>
        <Checkbox
          checked={regenerateCa}
          disabled={runtime.busy === "ca"}
          label={t("重新生成新证书（轮换 CA 密钥，完成后需重启 Cursor）")}
          onChange={setRegenerateCa}
        />
        {runtime.actionError && <p className={styles.error} role="alert">{runtime.actionError}</p>}
      </div>
    </ConfirmDialog>
    <ConfirmDialog
      open={caCommand !== null}
      busy={runtime.busy === "ca"}
      title={t("手动安装本地 CA")}
      cancelLabel={t("关闭")}
      confirmLabel={runtime.busy === "ca" ? t("等待系统授权…") : t("重试系统授权")}
      onCancel={() => {
        setCaCommand(null);
        refresh();
      }}
      onConfirm={() => void reinstallCa(false)}
    >
      <div className={styles.dialogBody}>
        <strong>{t("系统授权未完成，可重试或改用终端手动安装")}</strong>
        <p>{t("你可以点击“重试系统授权”再次唤起系统弹窗，或复制下方命令到终端执行；安装完成后刷新状态即可生效。")}</p>
        <pre className={styles.command}>{caCommand}</pre>
        <div>
          <Button size="small" onClick={() => void copyCaCommand()}>
            {caCopied ? t("已复制命令") : t("复制安装命令")}
          </Button>
        </div>
      </div>
    </ConfirmDialog>
    <ConfirmDialog open={removeTrustOpen} title={t("移除用户 CA 配置？")} busy={runtime.busy === "trust"} confirmLabel={t("移除")} onCancel={() => setRemoveTrustOpen(false)} onConfirm={() => void removeLinuxTrust()}>
      <p>{t("移除会关闭 Cursor 接管，并恢复由本应用写入的用户证书配置。请重启 Cursor 使更改生效。")}</p>
      {runtime.actionError && <p className={styles.error} role="alert">{runtime.actionError}</p>}
    </ConfirmDialog>
  </>;
}

function CursorSelfTestDialog({ open, models, plugins, onClose }: {
  open: boolean;
  models: readonly Model[];
  plugins: readonly PluginDescriptor[];
  onClose: () => void;
}) {
  const { locale } = useI18n();
  const [modelHash, setModelHash] = useState("");
  const [paid, setPaid] = useState(false);
  const [busy, setBusy] = useState(false);
  const [report, setReport] = useState<CursorSelfTestReport | null>(null);
  const [error, setError] = useState<string | null>(null);
  const inFlight = useRef(false);

  const modelOptions = useMemo(
    () => buildModelSelectOptions({
      models,
      plugins,
      locale,
      leading: [{ value: "", label: t("仅检查本地接管"), group: "Cursor" }],
      includeModelIdInLabel: true,
    }),
    [locale, models, plugins],
  );

  const selected = modelOptions.some((option) => option.value === modelHash) ? modelHash : "";

  useEffect(() => {
    if (!open) return;
    setModelHash("");
    setPaid(false);
    setReport(null);
    setError(null);
  }, [open]);

  const run = async () => {
    if (inFlight.current) return;
    inFlight.current = true;
    setBusy(true);
    setReport(null);
    setError(null);
    try {
      setReport(await controlApi.harnessCursorSelfTest({ model_id: selected || null, paid_model_test: Boolean(selected && paid) }));
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  return <Modal fullHeight open={open} title={t("Cursor 自检")} busy={busy} closeLabel={t("关闭")} submitLabel={report ? t("重新自检") : t("开始自检")} onClose={onClose} onSubmit={() => void run()}>
    <div className={styles.selfTest}>
      <FormField label={t("可选模型")} hint={t("支持已保存的供应商模型与已配置的插件模型；只有勾选下方选项才会发送生成请求。")}>
        <ModelSelect
          mode="single"
          value={selected}
          disabled={busy}
          label={t("自检模型")}
          options={modelOptions}
          onChange={(value) => { setModelHash(value); setPaid(false); setReport(null); setError(null); }}
        />
      </FormField>
      <Checkbox checked={Boolean(selected && paid)} disabled={busy || !selected} label={t("发送一次最小模型请求（可能产生少量 API 费用）")} onChange={(checked) => { setPaid(checked); setReport(null); setError(null); }} />
      <p className={styles.note}>{t("普通自检不会调用付费模型。自检不证明 Cursor 发起请求到模型返回的完整往返；请在 Cursor 中实际发送消息确认。")}</p>
      {busy && <p role="status">{t("正在逐项检查，请稍候…")}</p>}
      {error && <p className={styles.error} role="alert">{error}</p>}
      {report && <>
        <strong className={report.passed ? styles.passed : styles.error} role="status">{report.passed ? t("已执行的检查通过") : t("自检发现问题")}</strong>
        <ol className={styles.checks}>
          {report.checks.map((check, index) => <li key={`${check.layer}-${index}`} className={styles.check}>
            <div className={styles.checkHeading}><strong>{selfTestLayer(check.layer)}</strong><span className={check.status === "failed" ? styles.error : check.status === "passed" ? styles.passed : styles.note}>{check.status === "passed" ? t("通过") : check.status === "failed" ? t("失败") : t("跳过")}</span></div>
            <span>{selfTestCode(check.code)}</span>
            <small>{t("耗时 {duration} ms", { duration: check.duration_ms })}{check.http_status !== undefined ? ` · HTTP ${check.http_status}` : ""}</small>
          </li>)}
        </ol>
      </>}
    </div>
  </Modal>;
}

function runModeLabel(mode: RunMode) {
  return mode === "lite" ? t("轻量模式") : t("标准模式");
}

function caStateLabel(state: CaState) {
  switch (state) {
    case "ready": return t("当前状态：已安装并受系统信任");
    case "untrusted": return t("当前状态：已生成，尚未完成系统信任");
    case "missing": return t("当前状态：尚未生成本地 CA 证书");
    case "invalid": return t("当前状态：CA 证书文件损坏或已失效");
  }
}

function caStateClassName(state: CaState) {
  switch (state) {
    case "ready": return styles.passed;
    case "invalid": return styles.error;
    case "untrusted":
    case "missing":
      return styles.warning;
  }
}

function compatibilityLabel(compatibility: CursorCompatibility) {
  switch (compatibility) {
    case "in_range": return t("版本位于当前兼容范围内；具体功能仍需通过实际使用确认。");
    case "older": return t("版本低于当前兼容范围，建议升级 Cursor 后再使用接管。");
    case "newer": return t("版本高于当前兼容范围，部分协议可能变化；请通过自检和实际消息确认。");
    case "unknown": return t("无法判断版本兼容性，请通过自检和实际消息确认。");
  }
}

function selfTestLayer(layer: string) {
  switch (layer) {
    case "ca": return t("本地 CA");
    case "takeover": return t("Cursor 接管");
    case "backend_tcp": return t("管理服务端口");
    case "proxy_tcp": return t("代理端口");
    case "proxy_https": return t("代理 HTTPS");
    case "upstream": return t("模型服务连通性");
    case "model_call": return t("模型生成请求");
    default: return t("其他检查（{layer}）", { layer });
  }
}

function selfTestCode(code: string) {
  switch (code) {
    case "ca_ready": return t("本地 CA 已就绪。");
    case "ca_missing": return t("尚未创建本地 CA，请先完成 CA 初始化。");
    case "ca_untrusted": return t("本地 CA 尚未受信任，请先完成证书信任配置。");
    case "ca_invalid": return t("本地 CA 文件不完整或无效，请检查证书配置。");
    case "takeover_ready": return t("Cursor 本地代理配置已生效。");
    case "takeover_disabled": return t("Cursor 接管未开启，请先开启接管。");
    case "takeover_degraded": return t("Cursor 接管状态异常，请检查 CA 和代理配置。");
    case "backend_unavailable": return t("管理服务没有可用的监听地址。");
    case "backend_not_local": return t("管理服务地址不是本机回环地址，已停止探测。");
    case "backend_tcp_ok": return t("可以连接本地管理服务端口。");
    case "backend_tcp_failed": return t("无法连接管理服务端口，请检查服务是否正在运行。");
    case "backend_tcp_timeout": return t("连接管理服务端口超时。");
    case "proxy_unavailable": return t("本地代理尚未运行，无法进行代理探测。");
    case "proxy_not_local": return t("代理地址不是有效的本机回环地址，已停止探测。");
    case "proxy_tcp_ok": return t("可以连接本地代理端口。");
    case "proxy_tcp_failed": return t("无法连接代理端口，请检查接管是否已开启。");
    case "proxy_tcp_timeout": return t("连接本地代理端口超时。");
    case "ca_certificate_unavailable": return t("无法读取用于 HTTPS 探测的本地 CA 证书。");
    case "proxy_https_ok": return t("通过本地 CA 验证的代理 HTTPS 探测成功。");
    case "proxy_https_unexpected_response": return t("代理返回了非预期响应，请检查代理和证书配置。");
    case "proxy_https_failed": return t("代理 HTTPS 探测失败，请检查 CA 和本地代理。");
    case "proxy_https_timeout": return t("代理 HTTPS 探测超时。");
    case "model_not_selected": return t("未选择模型，已跳过服务地址检查。");
    case "paid_test_not_requested": return t("未授权付费模型测试，未发送生成请求。");
    case "upstream_endpoint_invalid": return t("模型服务地址无效，请检查已保存的模型配置。");
    case "upstream_client_failed": return t("无法创建模型服务连接，请检查出站代理设置。");
    case "upstream_reachable": return t("已收到 HTTP 响应；这仅证明地址可达，不代表凭据有效。");
    case "upstream_failed": return t("无法连接模型服务，请检查服务地址、网络和出站代理。");
    case "upstream_timeout": return t("连接模型服务超时。");
    case "plugin_model_ready": return t("插件运行时与账号凭据已就绪（未发送模型请求）。");
    case "plugin_runtime_unavailable": return t("插件运行时尚未就绪，请先在插件配置页安装运行时。");
    case "plugin_resource_unavailable": return t("插件尚未配置可用账号或凭据，请先在插件配置页添加账号。");
    case "plugin_model_unavailable": return t("所选插件模型不可用或已禁用，请刷新插件模型列表。");
    case "credential_unavailable": return t("无法读取模型密钥，请重新保存供应商密钥。");
    case "model_call_ok": return t("模型已返回有效文本并完成最小请求。");
    case "model_call_empty": return t("模型请求已结束，但没有返回有效文本。");
    case "model_call_failed": return t("最小模型请求失败，请检查模型名称、凭据和服务兼容性。");
    case "model_call_timeout": return t("最小模型请求超时。");
    default: return t("未识别的检查结果（{code}）", { code });
  }
}

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}
