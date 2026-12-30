import { useState } from "react";
import license from "../../../../../LICENSE?raw";
import notice from "../../../../../NOTICE?raw";
import { Button } from "../../ui/Button";
import { Modal } from "../../ui/Modal";
import { SettingRow } from "../../ui/SettingRow";
import { TitledCard } from "../../ui/TitledCard";
import styles from "./LegalNoticesCard.module.scss";

export function LegalNoticesCard() {
  const documents = {
    LICENSE: { title: t("软件许可证"), text: license },
    NOTICE: { title: t("版权与第三方声明"), text: notice },
  };
  const [selected, setSelected] = useState<keyof typeof documents | null>(null);

  return (
    <TitledCard title={t("许可与声明")}>
      {(["LICENSE", "NOTICE"] as const).map((name) => (
        <SettingRow
          key={name}
          title={<strong>{documents[name].title}</strong>}
          control={<Button variant="link" onClick={() => setSelected(name)}>{name}</Button>}
        />
      ))}
      {selected && (
        <Modal wide open title={documents[selected].title} closeLabel={t("关闭")} onClose={() => setSelected(null)}>
          <pre className={styles.text}>{documents[selected].text}</pre>
        </Modal>
      )}
    </TitledCard>
  );
}
