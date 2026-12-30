import { useMemo, useState } from "react";
import type { Strings } from "../i18n/strings";

interface Token {
  kind: "plain" | "kw" | "str" | "num" | "cmt" | "tag";
  text: string;
}

const KEYWORDS = new Set([
  "const", "let", "var", "function", "return", "if", "else", "for", "while", "switch",
  "case", "break", "continue", "import", "export", "from", "default", "type", "interface",
  "class", "extends", "implements", "new", "async", "await", "try", "catch", "finally",
  "throw", "true", "false", "null", "undefined", "void", "fn", "pub", "mod", "use",
  "struct", "enum", "impl", "trait", "match", "mut", "ref", "self", "Self", "crate",
  "super", "where", "in", "as", "def", "elif", "None", "True", "False", "lambda",
  "pass", "with", "yield", "package", "func", "go", "defer", "chan", "map", "range",
]);

function tokenizeLine(line: string): Token[] {
  const out: Token[] = [];
  let i = 0;
  const n = line.length;

  const push = (kind: Token["kind"], text: string) => {
    if (!text) return;
    const prev = out[out.length - 1];
    if (prev && prev.kind === kind) {
      prev.text += text;
    } else {
      out.push({ kind, text });
    }
  };

  while (i < n) {
    const ch = line[i];
    // Line comments: // or #
    if ((ch === "/" && line[i + 1] === "/") || (ch === "#" && (i === 0 || /\s/.test(line[i - 1])))) {
      push("cmt", line.slice(i));
      break;
    }
    // Strings: "...", '...', `...`
    if (ch === '"' || ch === "'" || ch === "`") {
      const quote = ch;
      let j = i + 1;
      while (j < n) {
        if (line[j] === "\\") {
          j += 2;
          continue;
        }
        if (line[j] === quote) {
          j += 1;
          break;
        }
        j += 1;
      }
      push("str", line.slice(i, j));
      i = j;
      continue;
    }
    // HTML/XML tag names `<div` or `</div`
    if (ch === "<" && (line[i + 1] === "/" || /[a-zA-Z]/.test(line[i + 1] || ""))) {
      let j = i + 1;
      if (line[j] === "/") j += 1;
      while (j < n && /[\w:-]/.test(line[j])) j += 1;
      push("tag", line.slice(i, j));
      i = j;
      continue;
    }
    // Numbers
    if (/[0-9]/.test(ch) && (i === 0 || !/[\w$]/.test(line[i - 1]))) {
      let j = i + 1;
      while (j < n && /[0-9a-fA-FxX._]/.test(line[j])) j += 1;
      push("num", line.slice(i, j));
      i = j;
      continue;
    }
    // Identifiers & keywords
    if (/[a-zA-Z_$]/.test(ch)) {
      let j = i + 1;
      while (j < n && /[\w$]/.test(line[j])) j += 1;
      const word = line.slice(i, j);
      push(KEYWORDS.has(word) ? "kw" : "plain", word);
      i = j;
      continue;
    }
    push("plain", ch);
    i += 1;
  }
  return out;
}

export function CodeViewer({
  content,
  strings,
  showToolbar = true,
}: {
  content: string;
  strings: Strings;
  showToolbar?: boolean;
}) {
  const [wrap, setWrap] = useState(false);

  const lines = useMemo(() => {
    const rawLines = content.split("\n");
    // Cap syntax tokenization at 2,500 lines so giant files stay snappy on older iPhones.
    const highlightLimit = 2_500;
    return rawLines.map((line, idx) => ({
      no: idx + 1,
      tokens: idx < highlightLimit ? tokenizeLine(line) : [{ kind: "plain" as const, text: line }],
    }));
  }, [content]);

  return (
    <div className="code-viewer-wrap">
      {showToolbar && (
        <div className="code-viewer-bar">
          <span className="muted-sm">{lines.length} {strings.linesUnit}</span>
          <button
            type="button"
            className={`mini-btn ${wrap ? "is-accent" : ""}`}
            onClick={() => setWrap((prev) => !prev)}
          >
            {wrap ? strings.wrapOn : strings.wrapOff}
          </button>
        </div>
      )}
      <div className={`code-lines ${wrap ? "is-wrap" : ""}`}>
        {lines.map((row) => (
          <div key={row.no} className="code-line-row">
            <span className="code-line-no">{row.no}</span>
            <span className="code-line-text">
              {row.tokens.length === 0
                ? " "
                : row.tokens.map((tok, i) =>
                    tok.kind === "plain" ? (
                      <span key={i}>{tok.text}</span>
                    ) : (
                      <span key={i} className={`tok-${tok.kind}`}>
                        {tok.text}
                      </span>
                    ),
                  )}
            </span>
          </div>
        ))}
      </div>
    </div>
  );
}
