import { useEffect, useMemo, useRef, useState } from "react";
import { controlApi } from "../../../api/client";
import type { CursorSelfTestReport, PluginDescriptor } from "../../../api/generated";
import type { Model } from "../../../api/models";
import { useI18n } from "../../../i18n/store";
import { buildModelSelectOptions } from "../../../shared/utils/modelOptions";
import { Checkbox } from "../../../ui/Checkbox";
import { FormField } from "../../../ui/FormControls";
import { Modal } from "../../../ui/Modal";
import { ModelSelect } from "../../../ui/ModelSelect";
import styles from "./CursorDiagnostics.module.scss";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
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

export function CursorSelfTestDialog({
  open,
  models,
  plugins,
  onClose,
}: {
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
      client: "cursor",
      leading: [{ value: "", label: t("仅检查本地接管"), group: "Cursor" }],
      includeModelIdInLabel: true,
      fallbackGroup: "Cursor",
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
      setReport(
        await controlApi.harnessCursorSelfTest({
          model_id: selected || null,
          paid_model_test: Boolean(selected && paid),
        }),
      );
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  return (
    <Modal
      fullHeight
      open={open}
      title={t("Cursor 自检")}
      busy={busy}
      closeLabel={t("关闭")}
      submitLabel={report ? t("重新自检") : t("开始自检")}
      onClose={onClose}
      onSubmit={() => void run()}
    >
      <div className={styles.selfTest}>
        <FormField
          label={t("可选模型")}
          hint={t("支持已保存的供应商模型与已配置的插件模型；只有勾选下方选项才会发送生成请求。")}
        >
          <ModelSelect
            mode="single"
            value={selected}
            disabled={busy}
            label={t("自检模型")}
            options={modelOptions}
            onChange={(value) => {
              setModelHash(value);
              setPaid(false);
              setReport(null);
              setError(null);
            }}
          />
        </FormField>
        <Checkbox
          checked={Boolean(selected && paid)}
          disabled={busy || !selected}
          label={t("发送一次最小模型请求（可能产生少量 API 费用）")}
          onChange={(checked) => {
            setPaid(checked);
            setReport(null);
            setError(null);
          }}
        />
        <p className={styles.note}>
          {t("普通自检不会调用付费模型。自检不证明 Cursor 发起请求到模型返回的完整往返；请在 Cursor 中实际发送消息确认。")}
        </p>
        {busy && <p role="status">{t("正在逐项检查，请稍候…")}</p>}
        {error && <p className={styles.error} role="alert">{error}</p>}
        {report && <>
          <strong className={report.passed ? styles.passed : styles.error} role="status">
            {report.passed ? t("已执行的检查通过") : t("自检发现问题")}
          </strong>
          <ol className={styles.checks}>
            {[...report.checks].sort((a, b) => Number(b.status === "failed") - Number(a.status === "failed")).map((check, index) => (
              <li key={`${check.layer}-${index}`} className={styles.check}>
                <div className={styles.checkHeading}>
                  <strong>{selfTestLayer(check.layer)}</strong>
                  <span
                    className={
                      check.status === "failed"
                        ? styles.error
                        : check.status === "passed"
                          ? styles.passed
                          : styles.note
                    }
                  >
                    {check.status === "passed" ? t("通过") : check.status === "failed" ? t("失败") : t("跳过")}
                  </span>
                </div>
                <span>{selfTestCode(check.code)}</span>
                <small>
                  {t("耗时 {duration} ms", { duration: check.duration_ms })}
                  {check.http_status !== undefined ? ` · HTTP ${check.http_status}` : ""}
                </small>
              </li>
            ))}
          </ol>
        </>}
      </div>
    </Modal>
  );
}
