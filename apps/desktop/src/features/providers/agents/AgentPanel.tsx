import { isTauri } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { Button } from "../../../ui/Button";
import { Card } from "../../../ui/Card";
import { Switch } from "../../../ui/Switch";
import { Select } from "../../../ui/Select";
import { VirtualList, type VirtualListApi } from "../../../ui/VirtualList";
import { useAgent, type AgentKind } from "./useAgent";
import styles from "./AgentPanel.module.scss";

function failure(code: string, codex: boolean) {
  if (codex) {
    if (code === "disabled" || code === "auth") return t("请先登录 ChatGPT 并选择当前账号。");
    if (code === "download") return t("无法下载官方 Codex CLI，请检查网络后重试。");
    if (code === "prompt" || code === "session") return t("Codex 请求失败，请检查网络、模型权限和剩余额度。");
    if (!["storage", "unsupported", "checksum", "effort", "model", "timeout"].includes(code)) return t("无法连接 Codex App Server（{code}）。", { code });
  }
  switch (code) {
    case "disabled": return t("请先安装并启用 Antigravity 插件。");
    case "download": return t("无法从 Google 下载 CLI，请检查网络后重试。");
    case "checksum": return t("CLI 校验失败，已阻止运行。");
    case "unsupported": return t("当前平台没有可用的官方 CLI。");
    case "storage": return t("无法写入 CLI 目录，请检查磁盘空间和权限。");
    case "login": return t("Google 登录未完成，请重新连接。");
    case "logout": return t("退出登录失败，请重新连接后再试。");
    case "check": return t("暂时无法确认 Google 登录状态，请检查网络后重试。");
    case "timeout": return t("会话已超时，请重新连接。");
    case "session": return t("无法创建会话，请检查网络和账号的 Antigravity 使用权限。");
    case "prompt": return t("Antigravity 请求失败，请检查网络、模型权限和剩余额度。");
    case "effort": return t("当前模型不支持所选推理强度，请重新连接后选择。");
    case "model": return t("官方 CLI 无法切换到所选模型。");
    default: return t("无法连接 Antigravity CLI（{code}）。", { code });
  }
}

interface Props {
  kind?: AgentKind;
  profileId?: string;
  enabled: boolean;
  cursorAcp: boolean;
  onCursorAcp: (allow: boolean) => void;
  delegation: boolean;
  busy: boolean;
  onDelegate: (allow: boolean) => void;
}

export function AgentPanel({ enabled, ...props }: Props) {
  if (!enabled || !isTauri()) {
    return <Card className={styles.panel}>{enabled ? t("请在 CR BYOK 桌面应用中打开此助手。") : t("请先启用插件。")}</Card>;
  }
  return <Session {...props} />;
}

function Session({ kind = "antigravity", profileId, cursorAcp, onCursorAcp, delegation, busy, onDelegate }: Omit<Props, "enabled">) {
  const { account, check, status, error, turns, models, model, levels, effort, setEffort, connect, action } = useAgent(kind, profileId);
  const codex = kind === "codex";
  const showLabel = codex ? t("在 Cursor 模型列表中显示 Codex") : t("在 Cursor 模型列表中显示 Antigravity");
  const taskLabel = codex ? t("允许 Cursor 委派给 Codex 子 Agent") : t("允许 Cursor 委派给 Antigravity 子 Agent");
  const [draft, setDraft] = useState("");
  const list = useRef<VirtualListApi | null>(null);
  const ready = status === "ready";
  const chatting = ready || status === "prompt" || status === "model";
  const offline = status === "idle" || status === "error";
  const authorized = account === "authorized";
  const hint = codex ? t("关闭面板会结束独立对话。子任务使用独立目录，工具授权请求会被拒绝。") : t("关闭面板会结束独立对话，Google 账号保持登录。子任务使用独立目录，官方 CLI 的工具授权请求会被拒绝。");
  const guide = codex ? t("开启委派后，主 Agent 编写的任务文本（可能含代码）会发送给 OpenAI。关闭面板后仍可委派。") : t("开启后，主 Agent 编写的任务文本（可能含代码）会发送给 Google。关闭面板后仍可委派。");
  const accountLabel = {
    checking: t("正在检查登录状态…"),
    missing: t("未安装 CLI"),
    authorized: codex ? t("已选择 ChatGPT 账号") : t("Google 已登录"),
    signedOut: t("Google 未登录"),
    expired: t("Google 授权已失效"),
    unknown: t("登录状态未知"),
  }[account];
  const primary = {
    checking: null,
    missing: codex ? t("下载并打开 Codex") : t("下载并登录"),
    signedOut: t("登录 Google"),
    expired: t("重新登录"),
    authorized: t("打开独立对话"),
    unknown: t("重新检查"),
  }[account];
  const label = {
    idle: null,
    connecting: codex ? t("正在启动 Codex App Server…") : t("正在启动 Antigravity CLI…"),
    download: t("正在下载并校验官方 CLI…"),
    login: t("请在系统浏览器中完成 Google 登录。"),
    ready: null,
    model: t("正在切换模型…"),
    prompt: t("正在回复…"),
    logout: t("正在退出登录…"),
    error: failure(error, codex),
  }[status];

  useEffect(() => {
    if (!turns.length) return;
    const frame = requestAnimationFrame(() => list.current?.scrollToIndex(turns.length - 1, "end"));
    return () => cancelAnimationFrame(frame);
  }, [turns]);

  function submit() {
    if (!ready || !draft.trim()) return;
    action({ type: "prompt", text: draft.trim(), model, effort: effort || undefined });
    setDraft("");
  }

  return (
    <Card className={styles.panel}>
      <div className={styles.row}>
        <strong>{codex ? "Codex App Server" : "Antigravity CLI"}</strong>
        <span role="status" className={styles.status} data-account={account}>{accountLabel}</span>
        {offline && primary && (
          <Button size="small" variant="primary" onClick={() => account === "unknown" ? check() : connect(codex || authorized ? "chat" : "login")}>
            {primary}
          </Button>
        )}
        {!codex && authorized && (ready || offline) && (
          <Button size="small" onClick={() => ready ? action({ type: "logout" }) : connect("logout")}>{t("退出登录")}</Button>
        )}
      </div>
      {label && (
        <div role="status" className={status === "error" ? styles.error : styles.note}>{label}</div>
      )}
      {offline && account === "missing" && <div className={styles.note}>{codex ? t("首次使用需下载并校验 OpenAI 官方 Codex CLI，完成后可关闭独立对话。") : t("首次使用会从 Google 下载并校验官方 Antigravity CLI，然后打开登录页面。")}</div>}
      {offline && authorized && (
        <div className={styles.note}>
          {cursorAcp || delegation
            ? t("Cursor 可直接使用下方已开启的功能，无需打开独立对话。")
            : codex ? t("要在 Cursor 中使用 Codex，请开启下方所需的功能。") : t("要在 Cursor 中使用 Antigravity，请开启下方所需的功能。")}
        </div>
      )}
      <div className={styles.row}>
        <span>{showLabel}</span>
        <Switch
          label={showLabel}
          checked={cursorAcp}
          disabled={busy}
          onChange={onCursorAcp}
        />
      </div>
      <div className={styles.note}>
        {codex ? t("刷新 Cursor 模型列表后选择 Codex。官方 CLI 会将本轮消息、所选文件和代码文本发给 OpenAI。切入或恢复时还会发送部分历史对话，切到其他模型时也会带上此前的对话。模型可用性以实际调用为准。") : t("登录后刷新 Cursor 模型列表。官方 CLI 会把本轮消息、所选文件和代码文本发给 Google。切入或恢复 Antigravity 时还会发送部分历史对话。切到其他模型时，该模型也能看到此前的对话。Antigravity 无法直接修改工作区。")}
      </div>
      <div className={styles.row}>
        <span>{taskLabel}</span>
        <Switch
          label={taskLabel}
          checked={delegation}
          disabled={busy}
          onChange={onDelegate}
        />
      </div>
      {!chatting && <div className={styles.note}>{guide}<br />{hint}</div>}
      {(chatting || turns.length > 0) && (
        <VirtualList
          items={turns}
          itemKey={(_, i) => i}
          className={styles.thread}
          estimatedItemHeight={140}
          empty={<div className={styles.note}>{guide}<br />{hint}</div>}
          onReady={(api) => { list.current = api; }}
        >
          {(turn) => (
            <div className={styles.turn}>
              <div className={styles.question} aria-label={t("你")}>{turn.question}</div>
              <strong>{codex ? "Codex" : "Antigravity"}</strong>
              <div>{turn.answer || (turn.reason || status === "error" ? t("未返回文本。") : "…")}</div>
              {turn.denied && <span className={styles.note}>{t("已拒绝工具权限请求。")}</span>}
              {turn.reason && turn.reason !== "end_turn" && <span className={styles.note}>{t("结束原因：{reason}", { reason: turn.reason })}</span>}
            </div>
          )}
        </VirtualList>
      )}
      {chatting && (
        <textarea
          rows={2}
          maxLength={64000}
          value={draft}
          aria-label={codex ? t("发送给 Codex") : t("发送给 Antigravity")}
          placeholder={t("输入消息，按 Enter 发送，Shift + Enter 换行")}
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
              event.preventDefault();
              submit();
            }
          }}
        />
      )}
      {!offline && (
        <div className={styles.row}>
          <Button onClick={() => action({ type: "disconnect" })}>{chatting ? t("结束会话") : t("取消")}</Button>
          {chatting && models.length > 0 && (
            <div className={styles.model}>
              <Select value={model} ariaLabel={t("模型")} options={models} disabled={!ready} onChange={(model) => action({ type: "model", model })} />
            </div>
          )}
          {chatting && levels.length > 0 && (
            <div className={styles.effort}>
              <Select value={effort} ariaLabel={t("推理强度")} options={levels} disabled={!ready} onChange={setEffort} />
            </div>
          )}
          {chatting && <Button variant="primary" disabled={!ready || !draft.trim()} onClick={submit}>{t("发送")}</Button>}
        </div>
      )}
    </Card>
  );
}
