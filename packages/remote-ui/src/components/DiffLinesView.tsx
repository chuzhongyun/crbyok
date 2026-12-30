interface DiffRow {
  kind: "add" | "del" | "ctx" | "hunk" | "meta";
  lineNo: string;
  sigil: string;
  text: string;
}

function parseUnifiedDiff(diffText: string): DiffRow[] {
  const rows: DiffRow[] = [];
  let oldLine = 1;
  let newLine = 1;
  const lines = diffText.split("\n");

  for (let i = 0; i < lines.length; i++) {
    const raw = lines[i];
    if (i === lines.length - 1 && raw === "") continue;
    if (raw.startsWith("--- ") || raw.startsWith("+++ ")) {
      continue;
    }
    const hunkMatch = /^@@\s+-(\d+)(?:,\d+)?\s+\+(\d+)(?:,\d+)?\s+@@(.*)$/.exec(raw);
    if (hunkMatch) {
      oldLine = Number.parseInt(hunkMatch[1], 10) || 1;
      newLine = Number.parseInt(hunkMatch[2], 10) || 1;
      // Only show hunk separator if there are already rows above it.
      if (rows.length > 0) {
        rows.push({ kind: "hunk", lineNo: "⋯", sigil: "", text: raw });
      }
      continue;
    }
    if (raw.startsWith("+")) {
      rows.push({
        kind: "add",
        lineNo: String(newLine++),
        sigil: "+",
        text: raw.slice(1),
      });
    } else if (raw.startsWith("-")) {
      rows.push({
        kind: "del",
        lineNo: String(oldLine++),
        sigil: "-",
        text: raw.slice(1),
      });
    } else if (raw.startsWith(" ")) {
      rows.push({
        kind: "ctx",
        lineNo: String(newLine),
        sigil: " ",
        text: raw.slice(1),
      });
      oldLine += 1;
      newLine += 1;
    } else {
      rows.push({ kind: "meta", lineNo: "", sigil: "", text: raw });
    }
  }
  return rows;
}

export function DiffLinesView({
  diff,
  maxHeight,
}: {
  diff: string;
  maxHeight?: number;
}) {
  const rows = parseUnifiedDiff(diff);
  if (rows.length === 0) return null;

  return (
    <div
      className="lined-diff"
      style={maxHeight ? { maxHeight: `${maxHeight}px` } : undefined}
    >
      {rows.map((row, idx) => (
        <div key={idx} className={`lined-diff-row is-${row.kind}`}>
          <span className="lined-diff-no">{row.lineNo}</span>
          <span className="lined-diff-sigil">{row.sigil}</span>
          <span className="lined-diff-code">{row.text || " "}</span>
        </div>
      ))}
    </div>
  );
}
