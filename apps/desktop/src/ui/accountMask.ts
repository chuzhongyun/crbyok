import type { AccountDisplayMode } from "../app/preferences";

const EMAIL_IN_TEXT = /\b([A-Za-z0-9._%+-]+)@([A-Za-z0-9.-]+\.[A-Za-z]{2,})\b/g;

function maskEmail(local: string, domain: string): string {
  const lead = local.slice(0, local.length >= 5 ? 2 : 1);
  const dot = domain.lastIndexOf(".");
  if (dot <= 0) return `${lead}***@${domain[0] ?? ""}***`;
  const host = domain.slice(0, dot);
  const tld = domain.slice(dot);
  return `${lead}***@${host[0] ?? ""}***${tld}`;
}

export function maskAccountDisplay(raw: string, mode: AccountDisplayMode): string {
  const value = raw.trim();
  if (!value || mode === "full") return raw;
  if (mode === "blur") {
    return "•".repeat(Math.min(12, Math.max(6, value.length)));
  }
  if (value.includes("***")) return raw;
  const at = value.indexOf("@");
  if (at > 0 && at < value.length - 1 && !/\s/.test(value)) {
    return maskEmail(value.slice(0, at), value.slice(at + 1));
  }
  if (value.length <= 4) {
    return `${value[0] ?? ""}***`;
  }
  if (value.length <= 6) {
    return `${value[0]}***${value[value.length - 1]}`;
  }
  return `${"*".repeat(Math.min(7, value.length - 4))}${value.slice(-4)}`;
}

/** Masks only embedded email addresses in secondary descriptions, keeping plans and labels intact. */
export function maskAccountText(text: string, mode: AccountDisplayMode): string {
  if (!text || mode === "full") return text;
  return text.replace(EMAIL_IN_TEXT, (match, local: string, domain: string) =>
    mode === "blur" ? "•".repeat(Math.min(12, Math.max(6, match.length))) : maskEmail(local, domain),
  );
}
