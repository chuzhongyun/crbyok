import type { LinkSessionItem, LinkTurnMetrics } from "@crbyok/remote-ui";

// History IDs encode a turn index. Live tools and adjacent messages may be
// interleaved, so adjacency alone never attributes a file to an answer.
export function historyFiles(items: LinkSessionItem[]) {
  const byTurn = new Map<string, Set<string>>();
  const answers = new Map<string, string>();
  for (const item of items) {
    if (item.kind === "tool" && item.file_path) {
      const turn = /^h-tool-(\d+)-\d+$/.exec(item.id)?.[1];
      if (!turn) continue;
      const paths = byTurn.get(turn) ?? new Set<string>();
      paths.add(item.file_path);
      byTurn.set(turn, paths);
    }
    if (item.kind === "assistant") {
      const turn = /^h-a-(\d+)-\d+$/.exec(item.id)?.[1];
      if (turn) answers.set(turn, item.id);
    }
  }
  const result = new Map<string, string[]>();
  for (const [turn, id] of answers) {
    const files = byTurn.get(turn);
    if (files) result.set(id, [...files]);
  }
  return result;
}
export function metrics(m?: LinkTurnMetrics | null) {
  const valid = (n?: number | null) =>
    n != null && Number.isFinite(n) && n >= 0 ? n : undefined;
  const speed = valid(m?.tok_per_sec_x100);
  return {
    total: valid(m?.total_tokens),
    output: valid(m?.output_tokens),
    duration: valid(m?.duration_ms),
    speed: speed === undefined ? undefined : speed / 100,
  };
}
