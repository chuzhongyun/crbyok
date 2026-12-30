import { useMemo, useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import type { Strings } from "../i18n/strings";

const FILE_EXT_RE =
  /^[\w./-]+\.(?:html|htm|css|scss|js|jsx|ts|tsx|rs|py|go|java|kt|swift|c|cpp|h|hpp|json|md|toml|yaml|yml|xml|sh|bash|zsh|sql|txt|env|lock)$/i;

interface MarkdownBodyProps {
  text: string;
  raw?: boolean;
  strings: Strings;
  knownFiles?: string[];
  onOpenFile?: (path: string) => void;
}

function resolveFileTarget(token: string, knownFiles: string[]): string | null {
  const clean = token.trim().replace(/^`+|`+$/g, "");
  if (!clean || clean.includes(" ") || clean.includes("://")) return null;
  const matches = knownFiles.filter((full) => full === clean || full.endsWith("/" + clean));
  if (matches.length === 1) return matches[0];
  if (matches.length > 1) return clean;
  if (FILE_EXT_RE.test(clean)) {
    return clean;
  }
  return null;
}

/**
 * Turns bare mentions of known session filenames (e.g. `index.html`) outside fenced
 * code blocks, inline code, and existing markdown links into clickable `crbyok-file:` links.
 */
function linkifyKnownFiles(markdown: string, knownFiles: string[]): string {
  if (knownFiles.length === 0) return markdown;
  const basenames = Array.from(
    new Set(
      knownFiles
        .map((p) => {
          const parts = p.replace(/\\/g, "/").split("/");
          return parts[parts.length - 1] || p;
        })
        .filter((name) => name.includes(".") && name.length >= 3),
    ),
  ).sort((a, b) => b.length - a.length);
  if (basenames.length === 0) return markdown;

  const escaped = basenames.map((n) => n.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  // Capture the left boundary because iOS 14 WebKit lacks lookbehind.
  const fileRe = new RegExp(`(^|[^\\w/.-])(${escaped.join("|")})(?![\\w/.-])`, "g");

  // Split by fenced code blocks first so we never touch code fences.
  const segments = markdown.split(/(```[\s\S]*?```)/g);
  return segments
    .map((seg, idx) => {
      if (idx % 2 === 1) return seg;
      // Also avoid inline code and markdown links `[...](...)`.
      const parts = seg.split(/(`[^`]+`|\[[^\]]*\]\([^)]*\))/g);
      return parts
        .map((part, pIdx) => {
          if (pIdx % 2 === 1) return part;
          return part.replace(fileRe, (_, prefix: string, match: string) => {
            const target = resolveFileTarget(match, knownFiles) ?? match;
            return `${prefix}[${match}](crbyok-file:${encodeURIComponent(target)})`;
          });
        })
        .join("");
    })
    .join("");
}

function CodeBlock({
  className,
  children,
  strings,
  knownFiles,
  onOpenFile,
}: {
  className?: string;
  children: React.ReactNode;
  strings: Strings;
  knownFiles: string[];
  onOpenFile?: (path: string) => void;
}) {
  const [copied, setCopied] = useState(false);
  const rawCode = String(children).replace(/\n$/, "");
  const langMatch = /language-([\w-]+)/.exec(className || "");
  const isBlock = Boolean(langMatch) || rawCode.includes("\n");

  if (!isBlock) {
    const fileTarget = onOpenFile ? resolveFileTarget(rawCode, knownFiles) : null;
    if (fileTarget && onOpenFile) {
      return (
        <button type="button" className="md-file-link" onClick={() => onOpenFile(fileTarget)}>
          {children}
        </button>
      );
    }
    return <code className="md-inline-code">{children}</code>;
  }

  const copyCode = async () => {
    try {
      await navigator.clipboard.writeText(rawCode);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    } catch {
      // Clipboard fallback ignored
    }
  };

  return (
    <div className="md-code-block">
      <div className="md-code-head">
        <span>{langMatch ? langMatch[1] : "code"}</span>
        <button type="button" className="md-copy-btn" onClick={() => void copyCode()}>
          {copied ? strings.copied : strings.copy}
        </button>
      </div>
      <pre className="md-pre">
        <code>{rawCode}</code>
      </pre>
    </div>
  );
}

export function MarkdownBody({
  text,
  raw = false,
  strings,
  knownFiles = [],
  onOpenFile,
}: MarkdownBodyProps) {
  const processed = useMemo(
    () => (raw || !onOpenFile ? text : linkifyKnownFiles(text, knownFiles)),
    [text, raw, knownFiles, onOpenFile],
  );

  if (raw) {
    return <pre className="md-raw">{text}</pre>;
  }
  return (
    <div className="md-body">
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        urlTransform={(url) => (url.startsWith("crbyok-file:") ? url : url)}
        components={{
          code({ className, children }) {
            return (
              <CodeBlock
                className={className}
                strings={strings}
                knownFiles={knownFiles}
                onOpenFile={onOpenFile}
              >
                {children}
              </CodeBlock>
            );
          },
          pre({ children }) {
            return <>{children}</>;
          },
          a({ href, children }) {
            if (href?.startsWith("crbyok-file:") && onOpenFile) {
              const target = decodeURIComponent(href.slice("crbyok-file:".length));
              return (
                <button type="button" className="md-file-link" onClick={() => onOpenFile(target)}>
                  {children}
                </button>
              );
            }
            return (
              <a href={href} target="_blank" rel="noreferrer">
                {children}
              </a>
            );
          },
        }}
      >
        {processed}
      </ReactMarkdown>
    </div>
  );
}
