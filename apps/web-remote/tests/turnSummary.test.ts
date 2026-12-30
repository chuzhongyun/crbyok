import { expect, test } from "vitest";
import { historyFiles, metrics } from "../src/session/turnSummary";
import type { LinkSessionItem } from "@crbyok/remote-ui";
const tool = (id: string, file_path: string): LinkSessionItem => ({
  kind: "tool",
  id,
  file_path,
  name: "edit",
  status: "ok",
  output: "",
  call_id: id,
  added_lines: 20,
  diff: "…(truncated)",
});
const answer = (id: string): LinkSessionItem => ({
  kind: "assistant",
  id,
  text: "",
});
test("history groups only matching turns, deduplicating files without adding repeated diffs", () => {
  const items = [
    tool("h-tool-1-1", "说明.md"),
    tool("h-tool-2-1", "a"),
    tool("h-tool-1-3", "说明.md"),
    tool("parallel", "b"),
    answer("h-a-1-4"),
    answer("h-a-2-5"),
  ];
  expect([...historyFiles(items)]).toEqual([
    ["h-a-1-4", ["说明.md"]],
    ["h-a-2-5", ["a"]],
  ]);
  expect(historyFiles(items.slice(3)).size).toBe(0);
  expect(historyFiles([tool("h-tool-1-1", ""), answer("h-a-1-3")]).size).toBe(
    0,
  );
});
test("missing measurements never imply zero usage or a price", () => {
  expect(metrics(null).total).toBeUndefined();
  expect(
    metrics({ output_tokens: 0, duration_ms: 80, tok_per_sec_x100: 1234 }),
  ).toEqual({ total: undefined, output: 0, duration: 80, speed: 12.34 });
  expect(metrics({ duration_ms: -1 }).duration).toBeUndefined();
});
