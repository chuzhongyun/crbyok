import { useConversationPreview } from "../../api/storage";
import { Button } from "../../ui/Button";
import { Modal } from "../../ui/Modal";
import { formatBytes } from "../../ui/ProgressBar";
import { StatusBadge } from "../../ui/StatusBadge";
import styles from "./StorageSettingsSection.module.scss";

function roleLabel(role: string): string {
  switch (role) {
    case "user": return t("用户");
    case "assistant": return t("助手");
    case "tool": return t("工具");
    default: return t("系统");
  }
}

export function ConversationPreviewModal({
  conversationId,
  busy,
  onClose,
  onTogglePin,
  onTruncate,
  onDelete,
  onExportMarkdown,
}: {
  conversationId: string | null;
  busy: boolean;
  onClose: () => void;
  onTogglePin: (conversationId: string, pinned: boolean) => void;
  onTruncate: (conversationId: string) => void;
  onDelete: (conversationId: string) => void;
  onExportMarkdown: (conversationId: string) => void;
}) {
  const previewQuery = useConversationPreview(conversationId);
  const data = previewQuery.data ?? null;
  const locked = Boolean(data && (data.pinned || data.active_run_id));
  const totalBytes = data ? data.payload_bytes + data.attachment_bytes : 0;

  return (
    <Modal
      open={conversationId !== null}
      wide
      title={data?.workspace_name
        ? t("对话预览 · {workspace}", { workspace: data.workspace_name })
        : t("对话预览")}
      busy={busy}
      closeLabel={t("关闭")}
      onClose={onClose}
      banner={data && (
        <div className={styles.rowBetween}>
          <div className={styles.convMeta}>
            <small className={styles.muted}>
              {t("{messages} 条消息 · {runs} 次运行 · 合计 {total}", {
                messages: data.message_count,
                runs: data.run_count,
                total: formatBytes(totalBytes),
              })}
              {data.attachment_bytes > 0
                ? `（${t("含附件 {size}", { size: formatBytes(data.attachment_bytes) })}）`
                : ""}
            </small>
            {data.workspace_path && (
              <small className={styles.muted} title={data.workspace_path}>
                {t("工作区：{path}", { path: data.workspace_path })}
              </small>
            )}
          </div>
          <div className={styles.actions}>
            <Button
              size="small"
              disabled={busy}
              onClick={() => onTogglePin(data.conversation_id, !data.pinned)}
            >
              {data.pinned ? t("取消置顶") : t("置顶保护")}
            </Button>
            <Button
              size="small"
              onClick={() => onExportMarkdown(data.conversation_id)}
            >
              {t("导出 Markdown")}
            </Button>
            {data.message_count > 20 && (
              <Button
                size="small"
                disabled={locked || busy}
                onClick={() => onTruncate(data.conversation_id)}
              >
                {t("历史瘦身")}
              </Button>
            )}
            <Button
              size="small"
              variant="danger"
              disabled={locked || busy}
              onClick={() => onDelete(data.conversation_id)}
            >
              {t("删除")}
            </Button>
          </div>
        </div>
      )}
    >
      {previewQuery.isLoading ? (
        <div className={styles.muted}>{t("正在加载对话内容…")}</div>
      ) : previewQuery.isError ? (
        <div className={styles.rowBetween}>
          <span className={styles.muted}>
            {previewQuery.error instanceof Error
              ? previewQuery.error.message
              : t("加载对话预览失败")}
          </span>
          <Button size="small" onClick={() => void previewQuery.refetch()}>
            {t("重试")}
          </Button>
        </div>
      ) : !data || data.messages.length === 0 ? (
        <div className={styles.muted}>{t("该对话暂无可预览的消息内容。")}</div>
      ) : (
        <div className={styles.previewList}>
          {data.total_checkpoint_messages > data.messages.length && (
            <small className={styles.muted}>
              {t("当前仅展示最近 {shown} 条消息（共 {total} 条）；如需完整记录请导出 Markdown。", {
                shown: data.messages.length,
                total: data.total_checkpoint_messages,
              })}
            </small>
          )}
          {data.messages.map((msg, index) => (
            <div key={index} className={styles.previewMsg}>
              <div className={styles.rowBetween}>
                <StatusBadge size="sm" tone={msg.role === "user" ? "info" : msg.role === "assistant" ? "success" : "neutral"}>
                  {roleLabel(msg.role)}
                </StatusBadge>
                <div className={styles.actions}>
                  {msg.tool_call_count > 0 && (
                    <small className={styles.muted}>
                      {t("工具调用 {count} 次", { count: msg.tool_call_count })}
                    </small>
                  )}
                  {msg.image_count > 0 && (
                    <small className={styles.muted}>
                      {msg.image_bytes > 0
                        ? t("图片 {count} 张（{size}）", { count: msg.image_count, size: formatBytes(msg.image_bytes) })
                        : t("图片 {count} 张", { count: msg.image_count })}
                    </small>
                  )}
                </div>
              </div>
              {msg.text && <pre>{msg.text}</pre>}
              {msg.truncated_text && (
                <small className={styles.muted}>{t("单条内容过长，已截断展示")}</small>
              )}
            </div>
          ))}
        </div>
      )}
    </Modal>
  );
}
