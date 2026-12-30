import { useState } from "react";
import type { WebGrant } from "../../api/generated";
import { FormField, TextInput } from "../../ui/FormControls";
import { Modal } from "../../ui/Modal";
import { Checkbox } from "../../ui/Checkbox";
import styles from "./RemoteControlPage.module.scss";

export function WebPermissionsDialog({
  initial,
  computerName,
  workspaces,
  busy,
  decide,
}: {
  initial?: WebGrant;
  computerName?: string;
  workspaces: string[];
  busy: boolean;
  decide: (grant: WebGrant | null, label?: string) => void;
}) {
  const [name, setName] = useState(computerName ?? "");
  const [grant, setGrant] = useState<WebGrant>(
    initial ?? { roots: [], messages: false, approvals: false, review: false },
  );
  const [verified, setVerified] = useState(false);
  const roots = grant.roots.filter((root) => workspaces.includes(root));
  const canAllow =
    verified &&
    roots.length > 0 &&
    (computerName === undefined ||
      (name.trim().length > 0 && name.length <= 64));
  return (
    <Modal
      open
      title={t("设置 Web 权限")}
      busy={busy}
      onClose={() => decide(null)}
      closeLabel={t("拒绝")}
      submitLabel={t("确认")}
      submitDisabled={!canAllow}
      onSubmit={() => {
        if (!canAllow) return;
        if (computerName === undefined) decide({ ...grant, roots });
        else decide({ ...grant, roots }, name.trim());
      }}
    >
      <div className={styles.stack}>
        {computerName !== undefined && (
          <FormField label={t("电脑名称")}>
            <TextInput
              value={name}
              maxLength={64}
              onChange={(e) => setName(e.target.value)}
            />
          </FormField>
        )}
        <Checkbox
          label={t("此权限适用于该账号的所有可信浏览器")}
          checked={verified}
          onChange={setVerified}
        />
        <strong>{t("允许访问的工作区")}</strong>
        {workspaces.length === 0 && (
          <span>{t("请先在 Cursor 打开工作区")}</span>
        )}
        {workspaces.map((path) => (
          <Checkbox
            key={path}
            label={path}
            checked={roots.includes(path)}
            onChange={(on) =>
              setGrant({
                ...grant,
                roots: on
                  ? [...roots, path]
                  : roots.filter((root) => root !== path),
              })
            }
          />
        ))}
        <Checkbox
          label={t("允许 WebRTC 直连。已授权浏览器可能获知本机网络地址，失败时使用加密中继。")}
          checked={grant.direct === true}
          onChange={(direct) => setGrant({ ...grant, direct })}
        />
        <strong>{t("附加权限")}</strong>
        <span className={styles.hint}>
          {t("只读可见源码、会话和输出。发送消息可让智能体操作电脑。")}
        </span>
        <Checkbox
          label={t("发送消息与控制任务")}
          checked={grant.messages}
          onChange={(messages) => setGrant({ ...grant, messages })}
        />
        <Checkbox
          label={t("处理审批")}
          checked={grant.approvals}
          onChange={(approvals) => setGrant({ ...grant, approvals })}
        />
        <Checkbox
          label={t("保留或撤销文件改动")}
          checked={grant.review}
          onChange={(review) => setGrant({ ...grant, review })}
        />
      </div>
    </Modal>
  );
}
