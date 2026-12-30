import type { LinkContextUsage } from "@crbyok/remote-ui";
import { tr } from "../i18n";
export function SessionUsage({ usage }: { usage?: LinkContextUsage | null }) {
  return (
    <div className="usage">
      <small>{tr("上下文占用")}</small>
      {usage && usage.max_tokens > 0 && usage.used_tokens >= 0 ? (
        <>
          <span>
            {usage.used_tokens.toLocaleString()} /{" "}
            {usage.max_tokens.toLocaleString()} tokens
          </span>
          <progress
            aria-label={tr("上下文占用")}
            value={usage.used_tokens}
            max={usage.max_tokens}
          />
        </>
      ) : (
        <small>{tr("暂无用量数据")}</small>
      )}
    </div>
  );
}
