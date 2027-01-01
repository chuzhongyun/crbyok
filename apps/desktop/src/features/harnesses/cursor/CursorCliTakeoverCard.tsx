import { copyTextToClipboard } from "../../../api/client";
import type { HarnessConfigState } from "../../../api/generated";
import {
  useCursorCliHarness,
  useGrokCliHarness,
  useSetCursorCliEnabled,
  useSetGrokCliEnabled,
} from "../../../api/harness";
import { Icon } from "../../../ui/Icon";
import { Switch } from "../../../ui/Switch";
import { TitledCard } from "../../../ui/TitledCard";
import { chevronDownIcon, informationOutlineIcon } from "../../../ui/icons";
import { useMessage } from "../../../ui/message";
import styles from "../HarnessPage.module.scss";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

function configStateLabel(state: HarnessConfigState): { label: string; className: string } {
  switch (state) {
    case "applied":
      return { label: t("已接管"), className: styles.statusSuccess };
    case "catalog_missing":
    case "sync_failed":
    case "port_mismatch":
      return { label: t("需刷新"), className: styles.statusWarning };
    case "conflict":
      return { label: t("配置冲突"), className: styles.statusDanger };
    case "not_taken_over":
    default:
      return { label: t("未接管"), className: styles.mutedValue };
  }
}

export function CursorCliTakeoverCard({ cursorProxyReady }: { cursorProxyReady: boolean }) {
  const cursorCliQuery = useCursorCliHarness();
  const grokCliQuery = useGrokCliHarness();
  const setCursorCliEnabled = useSetCursorCliEnabled();
  const setGrokCliEnabled = useSetGrokCliEnabled();
  const message = useMessage();

  const cursorCli = cursorCliQuery.data ?? null;
  const grokCli = grokCliQuery.data ?? null;

  const cursorCliBadge = cursorCli ? configStateLabel(cursorCli.config_state) : null;
  const grokCliBadge = grokCli ? configStateLabel(grokCli.config_state) : null;

  const toggleCursorCli = async (enabled: boolean) => {
    try {
      await setCursorCliEnabled.mutateAsync(enabled);
      message(
        enabled
          ? t("已开启 Cursor CLI（cursor-agent）接管，新开终端或重新加载 shell 配置后生效")
          : t("已关闭 Cursor CLI（cursor-agent）接管并清理 shell 包装块"),
      );
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const toggleGrokCli = async (enabled: boolean) => {
    try {
      const next = await setGrokCliEnabled.mutateAsync(enabled);
      message(
        enabled
          ? t("已开启 Grok CLI（grok）接管，已同步 {count} 个模型到 ~/.grok/config.toml", {
              count: next.synced_models,
            })
          : t("已关闭 Grok CLI（grok）接管并恢复 ~/.grok/config.toml"),
      );
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const copyValue = async (value: string) => {
    try {
      await copyTextToClipboard(value);
      message(t("已复制"));
    } catch (cause) {
      message(errorText(cause));
    }
  };

  const detailItems = [
    ...(cursorCli
      ? [
          {
            label: t("cursor-agent 包装配置"),
            value: (cursorCli.profile_paths ?? []).join(", ") || "—",
            copyable: (cursorCli.profile_paths ?? []).length > 0,
          },
          {
            label: t("cursor-agent 代理环境文件"),
            value: cursorCli.env_file_path,
            copyable: Boolean(cursorCli.env_file_path),
          },
        ]
      : []),
    ...(grokCli
      ? [
          {
            label: t("Grok CLI 配置文件"),
            value: grokCli.config_path,
            copyable: Boolean(grokCli.config_path),
          },
          {
            label: t("Grok CLI 本地网关"),
            value: grokCli.base_url,
            copyable: Boolean(grokCli.base_url),
          },
        ]
      : []),
  ];

  return (
    <TitledCard title={t("命令行工具接管")}>
      <div className={styles.cardBody}>
        <label className={styles.row} data-focus="cursor-cli">
          <span className={styles.rowLabel}>
            <strong>
              Cursor CLI (cursor-agent)
              {cursorCli && (
                <>
                  {" · "}
                  <span className={cursorCli.installed ? styles.statusSuccess : styles.mutedValue}>
                    {cursorCli.installed ? t("已检测到") : t("未检测到")}
                  </span>
                </>
              )}
            </strong>
            <small>
              {cursorCli?.enabled && !cursorProxyReady
                ? t("已写入 shell 包装函数，开启上方 Cursor 接管后将自动同步本地代理与 CA 环境变量。")
                : t("通过可逆 shell 包装函数在执行 cursor-agent 时按需注入本地代理与 CA，不改动二进制、不污染全局终端环境。")}
            </small>
          </span>
          <span className={styles.rowValue}>
            {cursorCliBadge && <span className={cursorCliBadge.className}>{cursorCliBadge.label}</span>}
            <Switch
              label={t("Cursor CLI（cursor-agent）接管")}
              checked={cursorCli?.enabled ?? false}
              disabled={!cursorCli || setCursorCliEnabled.isPending}
              onChange={(enabled) => void toggleCursorCli(enabled)}
            />
          </span>
        </label>

        <label className={styles.row} data-focus="grok-cli">
          <span className={styles.rowLabel}>
            <strong>
              Grok CLI (grok)
              {grokCli && (
                <>
                  {" · "}
                  <span className={grokCli.installed ? styles.statusSuccess : styles.mutedValue}>
                    {grokCli.installed ? t("已检测到") : t("未检测到")}
                  </span>
                </>
              )}
            </strong>
            <small>
              {grokCli?.enabled
                ? t("已通过标记块将 {count} 个可用模型同步至 ~/.grok/config.toml，直连本地网关，关闭即还原。", {
                    count: grokCli.synced_models,
                  })
                : t("通过可逆标记块向 ~/.grok/config.toml 注入自定义 [model.*] 路由，直连 CR BYOK 本地网关，不影响原有配置。")}
            </small>
          </span>
          <span className={styles.rowValue}>
            {grokCliBadge && <span className={grokCliBadge.className}>{grokCliBadge.label}</span>}
            <Switch
              label={t("Grok CLI（grok）接管")}
              checked={grokCli?.enabled ?? false}
              disabled={!grokCli || setGrokCliEnabled.isPending}
              onChange={(enabled) => void toggleGrokCli(enabled)}
            />
          </span>
        </label>

        {detailItems.length > 0 && (
          <details className={styles.modelDetails}>
            <summary>
              <Icon icon={informationOutlineIcon} size="1.15em" />
              {t("配置文件与本地网关路径")}
              <Icon icon={chevronDownIcon} className={styles.detailsChevron} size="1.25em" />
            </summary>
            <dl>
              {detailItems.map((item) => (
                <div key={item.label}>
                  <dt>{item.label}</dt>
                  <dd>
                    <code className={styles.codePath}>{item.value}</code>
                    {item.copyable && (
                      <button
                        type="button"
                        className={styles.textButton}
                        aria-label={`${t("复制")} ${item.label}`}
                        onClick={() => void copyValue(item.value)}
                      >
                        {t("复制")}
                      </button>
                    )}
                  </dd>
                </div>
              ))}
            </dl>
          </details>
        )}
      </div>
    </TitledCard>
  );
}
