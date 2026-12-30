import { tr } from "../i18n";
import { useState, useEffect } from "react";
import type { WorkspaceImageFile } from "@crbyok/remote-ui";
import type { Client } from "../connection/client";
export const raster = (mime: string) =>
  /^image\/(png|jpeg|gif|webp)$/.test(mime);
export function FilePreview({
  client,
  workspace,
  path,
  lazy = false,
}: {
  client: Client;
  workspace: string;
  path: string;
  lazy?: boolean;
}) {
  const [open, set] = useState(!lazy);
  const [content, show] = useState<{
    text?: string;
    src?: string;
    truncated?: boolean;
  }>({});
  useEffect(() => {
    if (!open) return;
    let current = true;
    async function read() {
      if (/\.(png|jpe?g|gif|webp)$/i.test(path)) {
        const image = await client.request<WorkspaceImageFile>("image", {
          workspace,
          path,
        });
        if (!current) return;
        if (image.too_large || !image.data_b64 || !raster(image.mime_type))
          show({ text: tr("图片超过 8 MiB 或格式不支持") });
        else
          show({
            src: "data:" + image.mime_type + ";base64," + image.data_b64,
          });
      } else {
        const result = await client.request<{
          content: string;
          truncated: boolean;
        }>("read", { workspace, path });
        if (current)
          show({ text: result.content, truncated: result.truncated });
      }
    }
    void read().catch(() => {
      if (current) show({ text: tr("无法读取此文件，请在电脑上核对") });
    });
    return () => {
      current = false;
    };
  }, [client, workspace, path, open]);
  if (!open) return <button onClick={() => set(true)}>{tr("读取文件")}</button>;
  return content.src ? (
    <img src={content.src} alt={path} />
  ) : (
    <>
      <pre>{content.text ?? tr("正在读取…")}</pre>
      {content.truncated && <p>{tr("仅显示前 512 KiB")}</p>}
    </>
  );
}
