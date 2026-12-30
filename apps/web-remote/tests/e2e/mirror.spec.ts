import { expect, test } from "@playwright/test";

test("native mirror applies snapshots and append deltas in browser WASM", async ({
  page,
}) => {
  await page.goto("/");
  const result = await page.evaluate(async () => {
    const path = "/src/connection/generated/remote_mirror.js";
    const wasm = await import(/* @vite-ignore */ path);
    await wasm.default();
    const mirror = new wasm.WebMirror("session-a");
    const initial = mirror.apply(
      JSON.stringify({
        session_id: "session-a",
        start: 0,
        count: 1,
        items: [{ kind: "assistant", id: "one", text: "hello" }],
        state: "running",
      }),
    );
    const updated = mirror.apply(
      JSON.stringify({
        session_id: "session-a",
        start: 1,
        count: 1,
        partial: true,
        append: { index: 0, path: "text", text: " world" },
      }),
    );
    let rejected = false;
    try {
      mirror.apply(
        JSON.stringify({ session_id: "session-b", start: 0, count: 0 }),
      );
    } catch {
      rejected = true;
    }
    mirror.free();
    return {
      initial: JSON.parse(initial),
      updated: JSON.parse(updated),
      rejected,
    };
  });
  expect(result.initial[0].text).toBe("hello");
  expect(result.updated[0].text).toBe("hello world");
  expect(result.rejected).toBe(true);
});

test("web mirror replays the same captured v2 frames as the native client", async ({
  page,
}) => {
  const { readFile } = await import("node:fs/promises");
  const frames = JSON.parse(
    await readFile("../../protocols/remote/fixtures/v2.json", "utf8"),
  );
  await page.goto("/");
  const text = await page.evaluate(async (frames) => {
    const path = "/src/connection/generated/remote_mirror.js";
    const wasm = await import(/* @vite-ignore */ path);
    await wasm.default();
    const mirror = new wasm.WebMirror("a");
    try {
      let latest = "";
      for (const frame of frames)
        if (frame.ev === "session")
          latest = mirror.apply(JSON.stringify(frame.d));
      return JSON.parse(latest)[0].text;
    } finally {
      mirror.free();
    }
  }, frames);
  expect(text).toBe("hello world");
});

test("the workbench receives the same final turn, content and isolation as native mirror_contract", async ({
  page,
}) => {
  const { readFile } = await import("node:fs/promises");
  const frames = JSON.parse(
    await readFile("../../protocols/remote/fixtures/v2.json", "utf8"),
  );
  await page.goto("/");
  const result = await page.evaluate(async (frames) => {
    const path = "/src/connection/generated/remote_mirror.js";
    const wasm = await import(/* @vite-ignore */ path);
    await wasm.default();
    const mirror = new wasm.WebMirror("a");
    try {
      const states = frames
        .filter((f: { ev: string }) => f.ev === "session")
        .map((f: { d: unknown }) =>
          JSON.parse(mirror.apply_view(JSON.stringify(f.d))),
        );
      const last = states.at(-1);
      let isolated = false;
      try {
        mirror.apply_view(
          JSON.stringify({
            session_id: "b",
            start: 0,
            count: 0,
            partial: false,
          }),
        );
      } catch {
        isolated = true;
      }
      return {
        isolated,
        active: states.some(
          (s: { active_turn_id: string }) => s.active_turn_id === "t",
        ),
        last,
      };
    } finally {
      mirror.free();
    }
  }, frames);
  expect(result.isolated).toBe(true);
  expect(result.active).toBe(true);
  expect(result.last.active_turn_id).toBeNull();
  expect(result.last.items).toHaveLength(1);
  expect(result.last.items[0].text).toBe("hello world");
});
