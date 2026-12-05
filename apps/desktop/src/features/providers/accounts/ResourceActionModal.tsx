import { useState } from "react";
import type {
  PluginResourceAction,
  PluginResourceActionCard,
  PluginResourceActionResult,
} from "../../../api/generated";
import { pluginText } from "../../../api/plugins";
import { useI18n } from "../../../i18n/store";
import { Button } from "../../../ui/Button";
import { Card } from "../../../ui/Card";
import { ConfirmDialog } from "../../../ui/ConfirmDialog";
import { Modal } from "../../../ui/Modal";
import styles from "./AccountPool.module.scss";

export function ResourceActionModal({
  action,
  cardAction,
  result,
  busy,
  error,
  onClose,
  onCardAction,
}: {
  action: PluginResourceAction | null;
  cardAction: PluginResourceAction | null;
  result: PluginResourceActionResult | null;
  busy: boolean;
  error: string | null;
  onClose: () => void;
  onCardAction: (action: PluginResourceAction, card: PluginResourceActionCard) => void;
}) {
  const { locale } = useI18n();
  const [pendingCard, setPendingCard] = useState<PluginResourceActionCard | null>(null);
  const title = result
    ? pluginText(result.title, locale)
    : action
      ? pluginText(action.displayName, locale)
      : t("资源详情");
  const cardActions = cardAction ? [cardAction] : [];

  return (
    <>
      <Modal
        compact
        open
        title={title}
        busy={busy}
        onClose={onClose}
        submitLabel={t("关闭")}
        onSubmit={onClose}
      >
        <div className={styles.actionBody}>
          {result?.description && (
            <span className={styles.actionDescription}>
              {pluginText(result.description, locale)}
            </span>
          )}
          {busy && <span className={styles.empty}>{t("正在加载…")}</span>}
          {error && <span className={styles.error} role="alert">{error}</span>}
          {!busy && !error && result && !result.description && result.cards.length === 0 && (
            <span className={styles.empty}>{t("没有可用的重置卡。")}</span>
          )}
          {!busy && !error && result && result.cards.length > 0 && (
            <div className={styles.actionCardList}>
              {result.cards.map((card) => (
                <Card key={card.id} className={styles.actionCard}>
                  <div className={styles.actionCardMain}>
                    <strong>{pluginText(card.title, locale)}</strong>
                    {card.status && <span>{formatActionStatus(card.status, locale)}</span>}
                    {card.grantedAtMs !== null && card.grantedAtMs !== undefined && (
                      <span>
                        {t("发放时间：{time}", { time: new Date(card.grantedAtMs).toLocaleString(locale) })}
                      </span>
                    )}
                    {card.expiresAtMs !== null && card.expiresAtMs !== undefined && (
                      <span>
                        {t("到期时间：{time}", { time: new Date(card.expiresAtMs).toLocaleString(locale) })}
                      </span>
                    )}
                    {card.fields.map((field) => (
                      <span key={field.id}>
                        {pluginText(field.label, locale)}: {field.value}
                      </span>
                    ))}
                  </div>
                  {cardActions.length > 0 && (
                    <div className={styles.actions}>
                      {cardActions.map((cardActionItem) => (
                        <Button
                          key={cardActionItem.id}
                          size="small"
                          disabled={busy || card.status !== "available"}
                          onClick={() =>
                            cardActionItem.destructive
                              ? setPendingCard(card)
                              : onCardAction(cardActionItem, card)}
                        >
                          {pluginText(cardActionItem.displayName, locale)}
                        </Button>
                      ))}
                    </div>
                  )}
                </Card>
              ))}
            </div>
          )}
        </div>
      </Modal>
      {pendingCard && cardAction && (
        <ConfirmDialog
          open
          title={t("使用重置卡")}
          busy={busy}
          confirmLabel={t("确认使用")}
          onCancel={() => setPendingCard(null)}
          onConfirm={() => {
            const card = pendingCard;
            setPendingCard(null);
            onCardAction(cardAction, card);
          }}
        >
          <p>{t("使用后会立即消耗这张重置卡，且无法恢复。确定继续吗？")}</p>
          <strong>{pluginText(pendingCard.title, locale)}</strong>
        </ConfirmDialog>
      )}
    </>
  );
}

function formatActionStatus(status: PluginResourceActionCard["status"], locale: string) {
  const value = typeof status === "string" ? status : pluginText(status, locale);
  switch (value.toLowerCase()) {
    case "available":
      return t("可用");
    case "redeemed":
    case "used":
      return t("已使用");
    case "expired":
      return t("已过期");
    default:
      return value;
  }
}
