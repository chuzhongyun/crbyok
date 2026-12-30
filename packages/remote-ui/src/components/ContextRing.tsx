import type { LinkContextUsage } from "../types";


export function ContextRing({ usage }: { usage: LinkContextUsage | null | undefined }) {
  if (!usage || (usage.used_tokens === 0 && usage.max_tokens === 0)) {
    return null;
  }
  const ratio =
    usage.max_tokens > 0 ? Math.min(1, Math.max(0, usage.used_tokens / usage.max_tokens)) : 0;
  const radius = 6.5;
  const circumference = 2 * Math.PI * radius;
  const dashOffset = circumference * (1 - ratio);
  const strokeColor = ratio > 0.85 ? "#ef4444" : ratio > 0.65 ? "#f59e0b" : "var(--accent)";

  return (
    <span className="context-ring" title={`${usage.used_tokens} / ${usage.max_tokens}`}>
      <svg width="16" height="16" viewBox="0 0 18 18" aria-hidden="true">
        <circle
          cx="9"
          cy="9"
          r={radius}
          fill="none"
          stroke="var(--border-strong)"
          strokeWidth="2.1"
        />
        <circle
          cx="9"
          cy="9"
          r={radius}
          fill="none"
          stroke={strokeColor}
          strokeWidth="2.1"
          strokeDasharray={circumference}
          strokeDashoffset={dashOffset}
          strokeLinecap="round"
          transform="rotate(-90 9 9)"
        />
      </svg>
      <span>
        {formatTokensCompact(usage.used_tokens)}
        {usage.max_tokens > 0 ? ` / ${formatTokensCompact(usage.max_tokens)}` : ""}
      </span>
    </span>
  );
}

export function formatTokensCompact(count: number): string {
  if (count >= 1_000_000) return `${(count / 1_000_000).toFixed(2)}M`;
  if (count >= 10_000) return `${Math.round(count / 1_000)}K`;
  if (count >= 1_000) return `${(count / 1_000).toFixed(2)}k`;
  return String(count);
}
