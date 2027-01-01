import { invoke, isTauri } from "@tauri-apps/api/core";
import { useEffect, useRef, useState, type ComponentProps } from "react";
import { useAccountDisplayMode } from "../../../app/preferences";
import { maskAccountText } from "../../../ui/accountMask";
import { Button } from "../../../ui/Button";
import { Card } from "../../../ui/Card";
import { ConfirmDialog } from "../../../ui/ConfirmDialog";
import { TextInput } from "../../../ui/FormControls";
import { VirtualList } from "../../../ui/VirtualList";
import { AgentPanel } from "./AgentPanel";
import styles from "./AgentPanel.module.scss";

type Profile = { id: string | null; label: string };
type Accounts = { selected: string | null; machineLabel: string | null; profiles: Profile[] };
type Operation = { type: "list" | "cancel" } | { type: "add"; label: string }
  | { type: "rename"; id: string | null; label: string }
  | { type: "select" | "remove"; id: string | null };

function manage(operation: Operation) {
  return invoke<Accounts>("antigravity_accounts", { operation });
}

function errorMessage(code: unknown) {
  switch (code) {
    case "duplicate": return t("此账号名称已被使用。");
    case "label": return t("请填写有效的账号名称。");
    case "isolation": return t("无法隔离新账号登录，已停止添加。");
    case "download": return t("无法从 Google 下载 CLI，请检查网络后重试。");
    case "checksum": return t("CLI 校验失败，已阻止运行。");
    case "auth":
    case "login":
    case "timeout": return t("Google 登录未完成，请重新连接。");
    default: return t("无法完成账号操作（{code}）。", { code: String(code) });
  }
}

type Props = Omit<ComponentProps<typeof AgentPanel>, "kind" | "profileId">;

export function AntigravityAccounts(props: Props) {
  if (!props.enabled || !isTauri()) return <AgentPanel {...props} />;
  return <Manager {...props} />;
}

function Manager(props: Props) {
  const [accounts, setAccounts] = useState<Accounts>();
  const [editing, setEditing] = useState<Profile | "new" | null>(null);
  const [remove, setRemove] = useState<Profile>();
  const [label, setLabel] = useState("");
  const [error, setError] = useState("");
  const [pending, setPending] = useState<Operation["type"]>();
  const generation = useRef(0);
  const signingIn = useRef(false);
  const mode = useAccountDisplayMode();

  async function run(op: Operation) {
    const current = ++generation.current;
    signingIn.current = op.type === "add";
    setError("");
    setPending(op.type);
    try {
      const next = await manage(op);
      if (generation.current !== current) return;
      setAccounts(next);
      setEditing(null);
      setRemove(undefined);
    } catch (cause) {
      if (generation.current === current && cause !== "cancelled") setError(errorMessage(cause));
    } finally {
      if (generation.current === current) {
        signingIn.current = false;
        setPending(undefined);
      }
    }
  }

  useEffect(() => {
    void run({ type: "list" });
    return () => {
      generation.current++;
      if (signingIn.current) void manage({ type: "cancel" }).catch(() => undefined);
    };
  }, []);

  function edit(item: Profile | "new" | null) {
    setEditing(item);
    setLabel(item && item !== "new" ? item.label : "");
    setError("");
  }

  const rows: Profile[] = accounts ? [
    { id: null, label: accounts.machineLabel ?? t("本机默认账号") }, ...accounts.profiles,
  ] : [];
  const busy = !!pending || props.busy;
  const display = (item: Profile) => maskAccountText(item.label, mode);

  return <>
    <Card className={styles.panel}>
      <div className={styles.row}>
        <strong>{t("Google 账号")}</strong>
        {!accounts && !pending && <Button size="small" onClick={() => void run({ type: "list" })}>{t("重试")}</Button>}
        {accounts && !editing && <Button size="small" disabled={busy} onClick={() => edit("new")}>{t("添加账号")}</Button>}
      </div>
      {rows.length > 0 && (
        <VirtualList items={rows} itemKey={(item) => item.id ?? "default"} className={styles.accounts}
          estimatedItemHeight={40} style={{ height: Math.min(4, rows.length) * 40 }}>
          {(item) => {
            const selected = item.id === accounts?.selected;
            return <div className={styles.profile}>
              <span title={display(item)}>{display(item)}</span>
              <Button size="small" disabled={busy || !!editing} onClick={() => edit(item)}>{t("重命名")}</Button>
              {item.id && !selected && <Button size="small" disabled={busy || !!editing} onClick={() => setRemove(item)}>{t("移除")}</Button>}
              <Button size="small" variant={selected ? "primary" : undefined} disabled={selected || busy || !!editing}
                onClick={() => void run({ type: "select", id: item.id })}>{selected ? t("当前账号") : t("切换到此账号")}</Button>
            </div>;
          }}
        </VirtualList>
      )}
      {editing && <form className={styles.row} onSubmit={(event) => {
        event.preventDefault();
        if (busy || !label.trim()) return;
        void run(editing === "new" ? { type: "add", label } : { type: "rename", id: editing.id, label });
      }}>
        <TextInput aria-label={t("账号名称")} value={label} disabled={busy} maxLength={64}
          placeholder={t("账号名称，如工作或个人")} onChange={(event) => setLabel(event.target.value)} />
        <Button size="small" type="submit" variant="primary" disabled={busy || !label.trim()}>
          {editing === "new" ? t("登录 Google") : t("保存")}
        </Button>
        <Button size="small" type="button" disabled={busy && pending !== "add"}
          onClick={() => pending === "add" ? void run({ type: "cancel" }) : edit(null)}>{t("取消")}</Button>
      </form>}
      {error && <div role="alert" className={styles.error}>{error}</div>}
      <div className={styles.note}>{pending === "add"
        ? t("正在准备独立登录，请在浏览器中完成 Google 授权。")
        : t("新增账号不会切换当前账号。切换会结束正在运行的任务和独立对话，Cursor 下次提问时会带上部分历史。")}</div>
    </Card>
    {accounts && <AgentPanel {...props} key={accounts.selected ?? "default"} profileId={accounts.selected ?? undefined} />}
    {remove && <ConfirmDialog open title={t("移除账号")} busy={busy} confirmLabel={t("移除")}
      onCancel={() => setRemove(undefined)} onConfirm={() => void run({ type: "remove", id: remove.id })}>
      <p>{t("将删除此账号在 CR BYOK 中的本地登录数据。再次使用时需要重新登录。")}</p>
      <strong>{display(remove)}</strong>
    </ConfirmDialog>}
  </>;
}
