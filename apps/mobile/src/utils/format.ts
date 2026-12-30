import { formatTokensCompact } from "@crbyok/remote-ui";
import type { ActiveConnectionStatus, LinkTurnMetrics } from "../bridge";
import type { EffectiveLang, Strings } from "../i18n/strings";

// Muted, editorial earthy/slate avatar palette inspired by BaoCode's iOS cards.
const AVATAR_PALETTE = [
  "#b86b4b",
  "#9d5c58",
  "#736f9c",
  "#8c7155",
  "#9c8749",
  "#4c8b82",
  "#5274a3",
  "#688563",
  "#8f6387",
];

export function hashColor(seed: string): string {
  let h = 0;
  for (let i = 0; i < seed.length; i += 1) {
    h = (h * 31 + seed.charCodeAt(i)) | 0;
  }
  return AVATAR_PALETTE[Math.abs(h) % AVATAR_PALETTE.length];
}

export function initialChar(text: string): string {
  const trimmed = text.trim();
  if (!trimmed) return "C";
  // Pick first meaningful CJK or alphanumeric char.
  const match = trimmed.match(/[\p{Script=Han}A-Za-z0-9]/u);
  const ch = match ? match[0] : Array.from(trimmed)[0] ?? "C";
  return ch.toUpperCase();
}

export function formatShortDate(ms: number, lang: EffectiveLang): string {
  if (!ms || ms <= 0) return "";
  const d = new Date(ms);
  const now = new Date();
  const sameDay =
    d.getFullYear() === now.getFullYear() &&
    d.getMonth() === now.getMonth() &&
    d.getDate() === now.getDate();
  if (sameDay) {
    return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
  }
  const yesterday = new Date(now);
  yesterday.setDate(now.getDate() - 1);
  if (
    d.getFullYear() === yesterday.getFullYear() &&
    d.getMonth() === yesterday.getMonth() &&
    d.getDate() === yesterday.getDate()
  ) {
    return lang === "en" ? "Yesterday" : "昨天";
  }
  if (lang === "en") {
    return d.toLocaleDateString("en-US", { month: "short", day: "numeric" });
  }
  return `${d.getMonth() + 1}月${d.getDate()}日`;
}

export function shortenHomePath(path: string): string {
  return path.replace(/^\/Users\/[^/]+/, "~").replace(/^\/home\/[^/]+/, "~");
}

export function workspaceDisplayName(path: string): string {
  const parts = path.replace(/\/+$/, "").split("/");
  return parts[parts.length - 1] || path;
}

export function formatTurnMetrics(
  metrics: LinkTurnMetrics | null | undefined,
  lang: EffectiveLang,
): { duration?: string; speed?: string; tokens?: string } | null {
  if (!metrics) return null;
  const out: { duration?: string; speed?: string; tokens?: string } = {};
  if (metrics.duration_ms && metrics.duration_ms > 0) {
    const secs = metrics.duration_ms / 1000;
    const rounded = secs >= 10 ? Math.round(secs).toString() : secs.toFixed(1).replace(/\.0$/, "");
    out.duration = lang === "en" ? `${rounded}s` : `${rounded} 秒`;
  }
  if (metrics.tok_per_sec_x100 && metrics.tok_per_sec_x100 > 0) {
    out.speed = `${(metrics.tok_per_sec_x100 / 100).toFixed(2)} tok/s`;
  }
  if (metrics.total_tokens && metrics.total_tokens > 0) {
    out.tokens = `${formatTokensCompact(metrics.total_tokens)} tokens`;
  }
  if (!out.duration && !out.speed && !out.tokens) return null;
  return out;
}

export function formatPathBadge(status: ActiveConnectionStatus, s: Strings): string {
  const kind = status.metrics?.path_kind;
  const label =
    kind === "lan_direct"
      ? s.lanDirect
      : kind === "p2p_direct"
        ? s.p2pDirect
        : kind === "relay"
          ? s.relay
          : s.connected;
  return status.metrics?.rtt_ms != null ? `${label} · ${status.metrics.rtt_ms}ms` : label;
}

export function formatFileSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}
