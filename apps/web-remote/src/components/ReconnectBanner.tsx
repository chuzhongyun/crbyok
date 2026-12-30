import { tr } from "../i18n";
export function ReconnectBanner({ offline }: { offline: boolean }) {
  return (
    <section className="card">
      <h2>{tr("正在恢复连接")}</h2>
      <p>
        {offline
          ? tr("请检查电脑是否休眠、网络或授权是否正常。")
          : tr("正在重新核对电脑身份、授权与会话状态。")}
      </p>
      <p>{tr("草稿会保留在此页。已发送的消息不会自动重发。")}</p>
    </section>
  );
}
