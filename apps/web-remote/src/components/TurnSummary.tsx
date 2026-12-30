import type { Client } from "../connection/client";
import { FilePreview } from "./FilePreview";
import type { LinkTurnMetrics } from "@crbyok/remote-ui";
import { metrics } from "../session/turnSummary";
import { tr } from "../i18n";
export function TurnSummary({
  data,
  client,
  workspace,
  files,
}: {
  data?: LinkTurnMetrics | null;
  files?: string[];
  client: Client;
  workspace: string;
}) {
  const info = metrics(data);
  const lines = [
    info.total != null &&
      tr("总计") + " " + info.total.toLocaleString() + " tokens",
    info.output != null &&
      tr("输出") + " " + info.output.toLocaleString() + " tokens",
    info.duration != null && info.duration + " ms",
    info.speed != null && info.speed + " tokens/s",
  ].filter(Boolean);
  return (
    <>
      {lines.length > 0 && (
        <small className="metrics">{lines.join(" · ")}</small>
      )}
      {!!files?.length && (
        <details>
          <summary>
            {tr("本轮工具涉及文件")} · {files.length}
          </summary>
          {files.map((file) => {
            const path = file.startsWith(workspace + "/")
              ? file.slice(workspace.length + 1)
              : file;
            if (
              !path ||
              path.startsWith("/") ||
              /[:\\]/.test(path) ||
              path.split("/").some((p) => p === ".." || p === "." || !p)
            )
              return <p key={file}>{file}</p>;
            return (
              <details key={file}>
                <summary>
                  {file} · {tr("当前工作区版本")}
                </summary>
                <FilePreview
                  client={client}
                  workspace={workspace}
                  path={path}
                  lazy
                />
              </details>
            );
          })}
        </details>
      )}
    </>
  );
}
