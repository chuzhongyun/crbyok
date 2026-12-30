import { before, after, test } from "node:test";
import assert from "node:assert/strict";
import { chromium } from "playwright";
import { preview } from "vite";

let browser, server;
before(async () => {
  server = await preview({ preview: { host: "127.0.0.1", port: 0 } });
  browser = await chromium.launch({
    channel: process.env.PLAYWRIGHT_CHANNEL || "chrome",
    headless: true,
  });
});
after(async () => {
  await browser?.close();
  server?.httpServer.close();
});

async function app(t, launch = []) {
  const page = await browser.newPage({
    viewport: { width: 390, height: 844 },
    locale: "zh-CN",
    isMobile: true,
    hasTouch: true,
  });
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  t.after(async () => {
    await page.close();
    assert.deepEqual(errors, []);
  });
  page.setDefaultTimeout(4000);
  await page.addInitScript((launch) => {
    const pc = { device_id: "pc", name: "Mac Studio" },
      w = { path: "/workspace/dev", name: "dev", clients: ["cursor"] };
    const state = {
      workspaces: [w],
      sessions: ["A", "B", "C"].map((k, n) => ({
        session_id: k,
        client: "cursor",
        workspace_path: w.path,
        title: ["修复同步", "更新模型", "测试预览"][n],
        state: !n ? "awaiting_input" : "idle",
        pending_approvals: !n ? 1 : 0,
        hydrated: true,
        last_outcome: n ? "completed" : undefined,
        updated_at_ms: Date.now() - 60000 * (3 - n),
      })),
      models: [{ id: "foo", label: "Model Foo", group: "Local", clients: ["cursor"] }],
      clients: [
        {
          id: "cursor",
          label: "Cursor",
          connected: true,
          enabled: true,
          supported: true,
          ready: true,
          epoch: 1,
        },
      ],
    };
    const current = { connected: true, connection_id: 1, ...pc, state };
    const handlers = {},
      listeners = {};
    let i = 0;
    window.trace = [];
    window.models = state.models;
    window.push = (name, payload) => {
      for (const id of listeners[name] ?? []) handlers[id]({ event: name, payload });
    };
    window.updateSession = (sid, fields) => {
      Object.assign(
        state.sessions.find((s) => s.session_id === sid),
        fields,
      );
      push("remote://status", structuredClone(current));
    };
    window.fileCalls = [];
    window.cursor = (ready, epoch) => {
      Object.assign(state.clients[0], { ready, epoch, connected: ready });
      push("remote://status", structuredClone(current));
    };
    window.view = (session_id, serial, seq = 1) => ({
      serial,
      seq,
      session_id,
      hydrated: true,
      before: session_id === "C" ? 12 : 0,
      state: session_id === "A" ? "awaiting_input" : "idle",
      items: [
        {
          id: session_id,
          kind: "assistant",
          text: current.device_id + " " + session_id + " 内容 " + serial,
        },
      ],
      pending_interactions:
        session_id === "A"
          ? [
              {
                interaction_id: "ask",
                turn_id: "turnA",
                title: "运行单元测试",
                detail: "cargo test",
                questions: [],
              },
            ]
          : [],
      earlier: false,
      file_changes: [
        {
          path: "a.txt",
          kind: "added",
          revision: "r1",
          restorable: true,
          added_lines: 1,
          removed_lines: 0,
          diff: "",
        },
      ],
    });
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
      unregisterListener(event, id) {
        listeners[event]?.delete(id);
      },
    };
    window.isTauri = true;
    window.__TAURI_INTERNALS__ = {
      transformCallback(fn) {
        handlers[++i] = fn;
        return i;
      },
      invoke: async (cmd, args) => {
        if (cmd === "plugin:event|listen") {
          (listeners[args.event] ??= new Set()).add(args.handler);
          return args.handler;
        }
        if (cmd === "load_offline_cache")
          return window.cachesByDevice?.[args.deviceId] ?? { state: null, sessions: {}, synced_ms: 0 };
        if (cmd === "plugin:deep-link|get_current") return launch;
        if (cmd === "connect_computer") {
          current.connection_id++;
          current.device_id = args.deviceId;
          return structuredClone(current);
        }
        if (cmd === "list_workspace_files" || cmd === "read_workspace_file") {
          fileCalls.push({ cmd, ...args });
          if (cmd === "list_workspace_files")
            return [{ name: "index.ts", path: "index.ts", is_dir: false, size_bytes: 12 }];
          return { path: args.path, content: "source " + args.workspace, truncated: false };
        }
        if (cmd === "session_action") {
          const {
            method,
            params: { session, serial },
          } = args;
          trace.push(args);
          if (method === "open") {
            const snapshot = view(session, serial);
            if (window.hold === session) {
              window.hold = null;
              await new Promise((r) => (window.release = r));
            }
            return snapshot;
          }
          if (method === "history")
            return { items: [{ kind: "assistant", id: "old", text: "旧记录" }], before: 0 };
          if (method === "send" && window.timeout) throw "unknown: timeout";
          if (method === "send" || method === "receipt")
            return { session_id: session || "C", turn_id: "t1" };
          if (method === "keep" || method === "undo")
            return { applied: args.params.targets.map((t) => t.path), conflicts: [] };
        }
        return {
          connection_status: structuredClone(current),
          mobile_identity: { fingerprint: "demo" },
          local_device_name: "山茶的手机",
          cache_enabled: true,
          list_computers: [pc, { device_id: "pc2", name: "Mac 2" }],
          list_nearby_computers: [],
          list_skills: [],
        }[cmd];
      },
    };
  }, launch);
  await page.goto(server.resolvedUrls.local[0]);
  await page.waitForFunction(() => document.querySelector(".conv-row"));
  return page;
}
const click = (p, s) =>
  p
    .locator(s)
    .first()
    .evaluate((e) => e.click());
const back = (p) => click(p, '[aria-label="Back"]');
const search = async (p, text) => {
  await p.fill(".search-box input", text);
  await click(p, ".conv-row");
};
const calls = (p, m) => p.evaluate((m) => trace.filter((a) => a.method === m), m);
const ready = (p, text) => p.getByText(text, { exact: false }).last().waitFor();
test("A → B → A ignores delayed replies, closes views and keeps separate drafts", async (t) => {
  const p = await app(t);
  await p.evaluate(() => (window.hold = "A"));
  await click(p, ".conv-row");
  await p.waitForFunction(() => !!window.release);
  await p.fill(".composer-input", "draft A");
  await back(p);
  await search(p, "更新");
  await ready(p, "pc B 内容");
  assert.equal(await p.inputValue(".composer-input"), "");
  await p.fill(".composer-input", "draft B");
  await back(p);
  assert.equal(await p.inputValue(".search-box input"), "更新");
  await search(p, "修复");
  await ready(p, "pc A 内容");
  const opens = await calls(p, "open");
  assert.deepEqual(
    opens.map((x) => x.params.session),
    ["A", "B", "A"],
  );
  assert.equal((await calls(p, "close")).length, 2);
  await p.evaluate(() => release());
  await ready(p, "pc A 内容 " + opens.at(-1).params.serial);
  assert.equal(await p.inputValue(".composer-input"), "draft A");
});
test("filters open one pending chat directly, Cursor restart and old disconnect cannot enable stale actions", async (t) => {
  const p = await app(t);
  await click(p, '[aria-label="Filter"]');
  await click(p, ".filter-chip:nth-child(3)");
  assert.equal(await p.locator(".conv-row").count(), 1);
  await click(p, ".conv-row");
  await ready(p, "运行单元测试");
  await p.fill(".composer-input", "draft");
  await p.evaluate(() => cursor(false, 2));
  await ready(p, "等待 Cursor 注册");
  assert.ok(
    await p
      .locator(".approval-actions button,.capsule-actions button,.composer-send")
      .evaluateAll((els) => els.length === 5 && els.every((e) => e.disabled)),
  );
  await p.evaluate(() => {
    window.hold = "A";
    cursor(true, 3);
  });
  await p.waitForFunction(() => !!window.release);
  assert.ok(await p.locator(".approval-actions button").first().isDisabled());
  await p.evaluate(() => {
    release();
    push("remote://disconnected", { device_id: "pc", connection_id: 0 });
  });
  await p.waitForFunction(() => !document.querySelector(".approval-actions button").disabled);
  assert.equal((await calls(p, "open")).length, 2);
  assert.equal((await calls(p, "answer")).length, 0);
  await p.fill(".answer-input", "先检查");
  await click(p, ".approval-actions button:last-child");
  assert.equal((await calls(p, "answer"))[0].params.verdict.reason, "先检查");
});
test("undo binds the displayed revision, shows deletions and blocks unknown originals", async (t) => {
  const p = await app(t);
  await search(p, "更新");
  await ready(p, "pc B 内容");
  await click(p, ".capsule-text-btn");
  await ready(p, "将删除的新文件 1");
  await p.evaluate(() => {
    const v = view("B", trace[0].params.serial, 2);
    v.file_changes[0].revision = "r2";
    push("remote://session", v);
  });
  await click(p, ".capsule-danger-btn");
  assert.deepEqual((await calls(p, "undo"))[0].params.targets, [{ path: "a.txt", revision: "r1" }]);
  await p.evaluate(() => {
    const v = view("B", trace[0].params.serial, 3);
    v.file_changes[0].restorable = false;
    v.file_changes[0].revision = "";
    push("remote://session", v);
  });
  await p.waitForFunction(() =>
    Array.from(document.querySelectorAll(".capsule-actions button")).every((e) => e.disabled),
  );
  await p.getByRole("button", { name: "重新读取改动" }).click();
  await p.waitForFunction(() => trace.filter((t) => t.method === "open").length === 2);
  assert.equal((await calls(p, "undo")).length, 1);
});
test("a readable index.html without an original can be kept but never undone", async (t) => {
  const p = await app(t);
  await p.setViewportSize({ width: 375, height: 667 });
  await openB(p);
  await p.evaluate(() => {
    const v = view("B", trace[0].params.serial, 2);
    v.file_changes = [{ ...v.file_changes[0], path: "index.html", kind: "unknown", restorable: false }];
    push("remote://session", v);
  });
  await ready(p, "可保留当前文件");
  assert.ok(await p.locator(".capsule-text-btn").isDisabled());
  assert.ok(await p.locator(".capsule-keep-btn").isEnabled());
  await click(p, ".changes-capsule-summary");
  await click(p, ".ac-file-row");
  await p.locator(".review-note").waitFor();
  for (const [version, state] of [[3, "running"], [4, "idle"]]) {
    await p.evaluate(([revision, state]) => {
      const v = view("B", trace[0].params.serial, revision);
      v.state = state;
      v.file_changes = [{ ...v.file_changes[0], path: "index.html", kind: "unknown", restorable: false }];
      push("remote://session", v);
    }, [version, state]);
    await ready(p, state === "running" ? "结束后将重新核对改动" : "可保留当前文件");
    assert.equal(await p.locator(".ac-file-actions .is-accent").isDisabled(), state === "running");
  }
  assert.match(await p.locator(".review-note").textContent(), /可保留当前文件/);
  for (const selector of [".ac-file-actions .is-danger", ".ac-bulk-grid button:first-child"])
    assert.ok(await p.locator(selector).isDisabled());
  for (const selector of [".ac-file-actions .is-accent", ".ac-bulk-grid button:last-child"])
    assert.ok(await p.locator(selector).isEnabled());
  await click(p, ".ac-file-actions .is-accent");
  assert.deepEqual((await calls(p, "keep"))[0].params.targets, [{ path: "index.html", revision: "r1" }]);
  assert.equal((await calls(p, "undo")).length, 0);
});
test("new chat stays local until send, timeout requires a receipt and never auto-replays", async (t) => {
  const p = await app(t);
  await click(p, '[aria-label="新建对话"]');
  await p.fill(".composer-input", "草稿");
  await back(p);
  await click(p, '[aria-label="新建对话"]');
  assert.equal(await p.inputValue(".composer-input"), "草稿");
  assert.equal((await calls(p, "open")).length, 0);
  await p.evaluate(() => (window.timeout = true));
  await click(p, ".composer-send");
  await ready(p, "查询发送结果");
  assert.ok(await p.locator(".composer-send").isDisabled());
  await click(p, ".delivery-warning button");
  await ready(p, "pc C 内容");
  const sends = await calls(p, "send");
  assert.equal(sends.length, 1);
  assert.equal(sends[0].params.session, null);
  assert.equal((await calls(p, "receipt"))[0].params.operation, sends[0].params.operation);
  await click(p, ".earlier-wrap button");
  await ready(p, "旧记录");
});
test("notification routes validate pairing, require switch confirmation and never approve by themselves", async (t) => {
  const p = await app(t, ["crbyok://session/pc/A?interaction=ask"]);
  await ready(p, "运行单元测试");
  await p.fill(".composer-input", "draft");
  await p.evaluate(() => push("deep-link://new-url", ["crbyok://session/stranger/A"]));
  await ready(p, "电脑未配对");
  await p.evaluate(() => push("deep-link://new-url", ["crbyok://session/pc2/A?interaction=old"]));
  await click(p, '[role="dialog"] .primary-btn');
  await ready(p, "pc2 A 内容");
  await ready(p, "已处理或已失效");
  assert.equal(await p.inputValue(".composer-input"), "");
  assert.equal((await calls(p, "answer")).length, 0);
});
test("invalid delta recovers once, answers are scoped to interaction and include free text", async (t) => {
  const p = await app(t);
  await click(p, ".conv-row");
  await ready(p, "运行单元测试");
  await p.evaluate(() => {
    const serial = trace[0].params.serial;
    push("remote://resync", serial);
    push("remote://resync", serial);
  });
  await p.waitForFunction(
    () => trace.length >= 2 && document.querySelector(".approval-actions button:not(:disabled)"),
  );
  assert.equal((await calls(p, "open")).length, 2);
  await p.evaluate(() => {
    const v = view("A", trace.filter((t) => t.method === "open").at(-1).params.serial, 3);
    v.pending_interactions[0].questions = [{ id: "q", prompt: "说明", options: [] }];
    push("remote://session", v);
  });
  await ready(p, "说明");
  assert.ok(await p.locator(".approval-actions button").isDisabled());
  await p.fill(".answer-input", "明天");
  await click(p, ".approval-actions button");
  assert.equal((await calls(p, "answer"))[0].params.verdict.answers[0].freeform_text, "明天");
});
test("background and offline stop and cancel stay disabled; foreground reopens once", async (t) => {
  const p = await app(t);
  await search(p, "更新");
  await ready(p, "pc B 内容");
  await p.evaluate(() => {
    const v = view("B", trace[0].params.serial, 2);
    Object.assign(v, {
      state: "running",
      active_turn_id: "t",
      queued_turns: [{ turn_id: "q", text: "正在排队" }],
    });
    push("remote://session", v);
  });
  await ready(p, "正在排队");
  assert.ok(await p.locator(".is-stop").isEnabled());
  await p.evaluate(() => {
    Object.defineProperty(document, "hidden", { configurable: true, value: true });
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await p.waitForFunction(() => document.querySelector(".is-stop")?.disabled);
  assert.ok(await p.locator(".queued-turn-cancel").isDisabled());
  assert.equal((await calls(p, "close")).length, 1);
  await p.evaluate(() => {
    delete document.hidden;
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await p.waitForFunction(() => trace.filter((a) => a.method === "open").length === 2);
  await p.waitForFunction(() => !!document.querySelector(".capsule-actions button:not(:disabled)"));
  await p.evaluate(() =>
    push("remote://status", { connection_id: 1, device_id: "pc", connected: false, state: null }),
  );
  await p.waitForFunction(() => document.querySelector(".capsule-actions button")?.disabled);
  await p.fill(".composer-input", "offline draft");
  assert.ok(await p.locator(".composer-send").isDisabled());
  assert.equal((await calls(p, "stop")).length, 0);
  assert.equal((await calls(p, "cancelQueued")).length, 0);
});
test("a new chat sends the selected context and effort together on the first turn", async (t) => {
  const p = await app(t);
  await p.evaluate(() => {
    Object.assign(models[0], {
      context_options: [{ value: "1m", label: "1M" }],
      effort_options: [{ value: "max", label: "Max" }],
      supports_fast: true,
    });
    updateSession("B", {});
  });
  await click(p, '[aria-label="新建对话"]');
  await click(p, ".meta-model-btn");
  await click(p, ".segmented button:last-child");
  await p.getByText("Model Foo", { exact: true }).click();
  await p.getByText("1M", { exact: true }).click();
  await p.getByText("Max", { exact: true }).click();
  await click(p, ".sheet-header button");
  await p.fill(".composer-input", "first");
  await click(p, ".composer-send");
  const [first] = await calls(p, "send");
  assert.equal(first.params.model, "foo");
  assert.deepEqual(first.params.model_params, { context: "1m", effort: "max" });
});
test("Cursor model parameters round-trip and partial edits keep the other selections", async (t) => {
  const p = await app(t);
  await p.evaluate(() => {
    Object.assign(models[0], {
      context_options: [{ value: "200k", label: "200K" }, { value: "1m", label: "1M" }],
      effort_options: [{ value: "high", label: "High" }, { value: "max", label: "Max" }],
      default_context: "200k",
      default_effort: "high",
      supports_fast: true,
    });
    updateSession("B", { model_id: "foo", model_params: { context: "1m", effort: "max", fast: true } });
  });
  await openB(p);
  const chip = p.locator(".meta-model-label");
  assert.match(await chip.textContent(), /1M · Max · Fast/);
  await click(p, ".meta-model-btn");
  assert.deepEqual(await p.locator(".param-row.is-selected span:first-child").allTextContents(), ["1M", "Max"]);
  await p.getByText("High", { exact: true }).click();
  await click(p, ".sheet-header button");
  await p.fill(".composer-input", "change effort");
  await click(p, ".composer-send");
  const [first] = await calls(p, "send");
  assert.equal(first.params.model, "foo");
  assert.deepEqual(first.params.model_params, { context: "1m", effort: "high", fast: true });
  await p.evaluate(() => updateSession("B", { model_params: { context: "1m", effort: "high", fast: true } }));
  await p.waitForFunction(() => document.querySelector(".meta-model-label").textContent.includes("沿用 Cursor"));
  assert.match(await chip.textContent(), /1M · High · Fast/);
  await p.fill(".composer-input", "continue");
  await click(p, ".composer-send");
  const [, second] = await calls(p, "send");
  assert.equal(second.params.model, undefined);
  assert.equal(second.params.model_params, undefined);
  await click(p, ".meta-model-btn");
  await p.getByText("200K", { exact: true }).click();
  await click(p, ".sheet-header button");
  await p.fill(".composer-input", "change context");
  await click(p, ".composer-send");
  assert.deepEqual((await calls(p, "send"))[2].params.model_params, { context: "200k", effort: "high", fast: true });
  await p.evaluate(() => updateSession("B", { model_params: null }));
  await p.waitForFunction(() => document.querySelector(".meta-model-label").textContent === "沿用 Cursor · Model Foo");
});
test("model overrides and parameters never carry across sessions", async (t) => {
  const p = await app(t);
  await search(p, "更新");
  await ready(p, "pc B 内容");
  await click(p, ".meta-model-btn");
  await click(p, ".segmented button:last-child");
  await p.getByText("Model Foo", { exact: true }).click();
  assert.equal(await p.getByText("200K", { exact: true }).count(), 0);
  await click(p, ".sheet-header button");
  await back(p);
  await search(p, "测试预览");
  await ready(p, "pc C 内容");
  await p.fill(".composer-input", "hi");
  await click(p, ".composer-send");
  const [send] = await calls(p, "send");
  assert.equal(send.params.model, undefined);
  assert.equal(send.params.model_params, undefined);
});
test("a delayed A reply cannot replace B or route an approval to it", async (t) => {
  const p = await app(t);
  await p.evaluate(() => (window.hold = "A"));
  await click(p, ".conv-row");
  await p.waitForFunction(() => !!window.release);
  await back(p);
  await search(p, "更新");
  await ready(p, "pc B 内容");
  await p.evaluate(() => release());
  await click(p, ".changes-capsule-summary");
  await click(p, ".ac-bulk-grid button:first-child");
  await click(p, ".undo-confirm-actions button:last-child");
  const [action] = await calls(p, "undo");
  assert.equal(action.params.session, "B");
  assert.deepEqual(action.params.targets, [{ path: "a.txt", revision: "r1" }]);
  assert.equal(await p.locator(".approval-card").count(), 0);
});
test("a fresh list alone cannot unlock an unhydrated chat, a wrong connection push is ignored", async (t) => {
  const p = await app(t);
  await p.evaluate(() => {
    const base = view;
    window.view = (...args) => ({ ...base(...args), hydrated: false });
  });
  await search(p, "更新");
  await ready(p, "pc B 内容");
  await p.fill(".composer-input", "hi");
  assert.ok(await p.locator(".composer-send").isDisabled());
  await p.evaluate(() =>
    push("remote://session", {
      ...view("B", trace[0].params.serial, 2),
      hydrated: true,
      connection_id: 0,
    }),
  );
  assert.ok(await p.locator(".composer-send").isDisabled());
  await p.evaluate(() =>
    push("remote://session", {
      ...view("B", trace[0].params.serial, 3),
      hydrated: true,
      connection_id: 1,
    }),
  );
  await p.waitForFunction(() => !document.querySelector(".composer-send").disabled);
});

test("undo confirmation keeps file names and actions separate at 320px", async (t) => {
  const p = await app(t);
  await p.setViewportSize({ width: 320, height: 640 });
  await search(p, "更新");
  await ready(p, "pc B 内容");
  await click(p, ".capsule-text-btn");
  await ready(p, "将删除的新文件 1");
  assert.ok(
    await p.locator(".changes-confirm").evaluate((box) => {
      const label = box.querySelector(".changes-strip-warn").getBoundingClientRect();
      const buttons = box.querySelectorAll("button");
      return (
        [...buttons].every(
          (b) => b.getBoundingClientRect().top >= label.bottom && b.scrollWidth <= b.clientWidth,
        ) && box.scrollWidth <= box.clientWidth
      );
    }),
  );
});
test("an approval resolved by desktop preserves entered text and cannot be sent again", async (t) => {
  const p = await app(t);
  await click(p, ".conv-row");
  await ready(p, "运行单元测试");
  await p.fill(".answer-input", "这次先不要执行");
  await p.evaluate(() =>
    push("remote://session", {
      ...view("A", trace[0].params.serial, 2),
      state: "running",
      pending_interactions: [],
    }),
  );
  await ready(p, "已处理或已失效");
  await ready(p, "这次先不要执行");
  assert.equal(await p.locator(".approval-actions").count(), 0);
  assert.equal((await calls(p, "answer")).length, 0);
});

test("long conversations preserve the visible message when older turns are loaded", async (t) => {
  const p = await app(t);
  await p.evaluate(() => {
    const original = view;
    window.view = (...args) => {
      const v = original(...args);
      v.items = Array.from({ length: 40 }, (_, i) => ({
        id: "m" + i,
        kind: "assistant",
        text: "message " + i + " " + "x ".repeat(250),
      }));
      return v;
    };
    const invoke = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      if (args?.method === "open") window.started = performance.now();
      return invoke(cmd, args);
    };
  });
  await search(p, "测试预览");
  await p.waitForFunction(() => document.querySelectorAll(".msg-assistant").length === 40);
  const info = await p.evaluate(async () => {
    const scroll = document.querySelector(".chat-scroll");
    const rendered = performance.now() - started;
    const payload = view("C", trace[0].params.serial, 2);
    const bytes = new TextEncoder().encode(JSON.stringify(payload)).length;
    scroll.scrollTop = 100;
    const anchor = document.querySelector(".msg-assistant");
    const top = anchor.getBoundingClientRect().top;
    document.querySelector(".earlier-wrap button").click();
    for (let i = 0; i < 10; i++) await new Promise(requestAnimationFrame);
    const drift = Math.abs(anchor.getBoundingClientRect().top - top);
    // Simulated WebView payloads only. Preserve the prepended page during live updates.
    let total = 0;
    const start = performance.now();
    for (let seq = 2; seq <= 11; seq++) {
      const update = view("C", trace[0].params.serial, seq);
      update.items.at(-1).text += " stream " + seq;
      total += new TextEncoder().encode(JSON.stringify(update)).length;
      push("remote://session", update);
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    return {
      rendered: Math.round(rendered),
      bytes,
      simulatedBytesPerSecond: Math.round((total * 1000) / (performance.now() - start)),
      drift,
    };
  });
  t.diagnostic(JSON.stringify(info));
  await ready(p, "stream 11");
  await ready(p, "旧记录");
  assert.equal(await p.locator(".msg-assistant").count(), 41);
  assert.ok(info.drift <= 2);
});

test("auto keep only includes new verified files edited in this observed turn", async (t) => {
  const p = await app(t);
  await p.evaluate(() =>
    localStorage.setItem("crbyok.mobile.prefs.v2", JSON.stringify({ autoKeepChanges: true })),
  );
  await p.reload();
  await search(p, "更新");
  await ready(p, "pc B 内容");
  await p.evaluate(() => {
    const v = view("B", trace[0].params.serial, 2);
    v.state = "running";
    v.active_turn_id = "t";
    for (const path of ["edited.ts", "stale.ts", "a.txt"])
      v.items.push({
        id: path,
        kind: "tool",
        call_id: path,
        name: "edit_file",
        status: "completed",
        output: "",
        file_path: path,
      });
    window.round = v;
    push("remote://session", v);
  });
  await p.waitForSelector(".is-stop");
  await p.evaluate(() => {
    const file_changes = ["a.txt", "edited.ts", "desktop.ts", "stale.ts"].map((path) => ({
      ...round.file_changes[0],
      matches_cursor: path !== "stale.ts",
      path,
    }));
    push("remote://session", { ...round, state: "idle", active_turn_id: null, seq: 3, file_changes });
  });
  await p.waitForFunction(() => document.querySelector(".capsule-count")?.textContent.includes("4"));
  assert.equal((await calls(p, "keep")).length, 0);
  await p.evaluate(() => updateSession("B", { last_outcome: "completed", completed_turn_id: "t" }));
  await p.waitForFunction(() => trace.some((t) => t.method === "keep"));
  assert.equal((await calls(p, "keep"))[0].params.automatic_turn, "t");
  assert.deepEqual(
    (await calls(p, "keep")).map((c) => c.params.targets),
    [[{ path: "edited.ts", revision: "r1" }]],
  );
});

const openB = async (p) => {
  await search(p, "更新");
  await ready(p, "pc B 内容");
};
const chooseBRoots = async (p) => {
  await p.evaluate(() =>
    updateSession("B", {
      workspace_path: "/client/dev",
      workspace_paths: ["/client/dev", "/server/dev"],
    }),
  );
};

test("explicit root and path survive navigation and travel with the draft", async (t) => {
  const p = await app(t);
  await chooseBRoots(p);
  await openB(p);
  await click(p, ".composer-attach");
  await p.getByText("插入工作区文件路径", { exact: true }).click();
  await p.selectOption(".root-picker select", "/server/dev");
  await p.locator(".file-row").first().click();
  await ready(p, "@/server/dev/index.ts");
  await back(p);
  await click(p, ".conv-row");
  await ready(p, "@/server/dev/index.ts");
  await p.fill(".composer-input", "检查这个文件");
  await click(p, ".composer-send");
  const [sent] = await calls(p, "send");
  assert.deepEqual(sent.params.references, [{ workspace: "/server/dev", path: "index.ts" }]);
  await p.waitForFunction(() => !document.querySelector(".path-chips"));
});

test("iOS 14 Markdown renders links without Object.hasOwn or RegExp lookbehind", async (t) => {
  const p = await app(t);
  await p.evaluate(() => {
    delete Object.hasOwn;
    window.RegExp = new Proxy(RegExp, {
      construct(target, args) {
        if (/\(\?<[!=]/.test(args[0])) throw new SyntaxError("Unsupported lookbehind");
        return Reflect.construct(target, args);
      },
    });
    const base = view;
    window.view = (...args) => {
      const v = base(...args);
      v.items[0].text += " **完成** a.txt，a.txt /a.txt ba.txt a.txt.bak https://example.org";
      return v;
    };
  });
  await openB(p);
  assert.equal(await p.locator(".md-body strong").textContent(), "完成");
  assert.deepEqual(await p.locator(".md-file-link").allTextContents(), ["a.txt", "a.txt"]);
  assert.match(await p.locator(".md-body").textContent(), /a\.txt，a\.txt/);
  assert.equal(await p.locator(".md-body a").getAttribute("href"), "https://example.org");
});

test("ambiguous Markdown names require a root before reading", async (t) => {
  const p = await app(t);
  await chooseBRoots(p);
  await p.evaluate(() => {
    const base = view;
    window.view = (...args) => {
      const v = base(...args);
      v.items[0].text += " index.ts";
      v.file_changes = ["/client/dev/index.ts", "/server/dev/index.ts"].map((path) => ({
        ...v.file_changes[0],
        path,
      }));
      return v;
    };
  });
  await openB(p);
  await p.locator(".md-file-link").first().click();
  await ready(p, "请选择目录后再打开文件");
  assert.equal(await p.evaluate(() => fileCalls.length), 0);
  await p.selectOption(".root-picker select", "/server/dev");
  await p.waitForFunction(() => fileCalls.some((f) => f.cmd === "read_workspace_file"));
  assert.deepEqual(await p.evaluate(() => fileCalls.map((f) => [f.workspace, f.path])), [
    ["/server/dev", "index.ts"],
  ]);
});

test("task output subscribes on demand, isolates late events and stops only the target", async (t) => {
  const p = await app(t);
  await p.evaluate(() =>
    updateSession("B", {
      tasks: [
        { id: "task-1", label: "npm test", can_stop: true, since_ms: Date.now(), shell: true },
        { id: "task-2", label: "read only", can_stop: false, since_ms: Date.now(), shell: true },
      ],
    }),
  );
  await openB(p);
  assert.equal((await calls(p, "watchOutput")).length, 0);
  assert.equal(await p.locator(".task-row .is-danger").count(), 1);
  await click(p, ".task-toggle");
  await p.waitForFunction(() => trace.some((t) => t.method === "watchOutput"));
  await p.evaluate(() => {
    window.watch = trace.find((t) => t.method === "watchOutput").params;
    push("remote://output", { ...watch, connection_id: 1, tail: "first output", updated: Date.now() });
  });
  await ready(p, "first output");
  await p.locator(".task-toggle").nth(1).click();
  await p.waitForFunction(() => trace.filter((t) => t.method === "watchOutput").length === 2);
  await p.evaluate(() => {
    push("remote://output", { ...watch, connection_id: 1, tail: "late output", updated: Date.now() });
  });
  assert.equal(await p.getByText("late output").count(), 0);
  await click(p, ".task-row .is-danger");
  await click(p, ".session-confirm .is-danger");
  assert.equal((await calls(p, "stopTask"))[0].params.task, "task-1");
  assert.equal((await calls(p, "stop")).length, 0);
  await back(p);
  await p.waitForFunction(() => trace.filter((t) => t.method === "unwatchOutput").length === 2);
  const watched = (await calls(p, "watchOutput")).map((t) => t.params.subscription);
  assert.deepEqual(
    (await calls(p, "unwatchOutput")).map((t) => t.params.subscription),
    watched,
  );
});

test("failed command shows its last lines and offline tasks stay read-only", async (t) => {
  const p = await app(t);
  await p.evaluate(() =>
    updateSession("B", {
      tasks: [{ id: "x", label: "npm test", can_stop: true, since_ms: Date.now(), shell: true }],
    }),
  );
  await openB(p);
  await p.evaluate(() => {
    const v = view("B", trace[0].params.serial, 2);
    v.items.push({
      kind: "tool",
      name: "shell",
      id: "shell",
      status: "failed",
      call_id: "c",
      duration_ms: 3200,
      output: "$ cargo test\n" + "x".repeat(8000) + "\nlast error",
    });
    push("remote://session", v);
  });
  await ready(p, "last error");
  await p.evaluate(() => cursor(false, 3));
  await p.waitForFunction(() => document.querySelector(".task-row .is-danger")?.disabled);
  assert.ok(await p.locator(".task-toggle").isDisabled());
  assert.equal((await calls(p, "watchOutput")).length, 0);
});

test("favorites stay local, recent sessions and archive filter respect desktop marks", async (t) => {
  const p = await app(t);
  await openB(p);
  await click(p, '[aria-label="More"]');
  await p.getByText("加入本机收藏", { exact: true }).click();
  await p.getByText("取消本机收藏", { exact: true }).waitFor();
  await p.evaluate(() => {
    updateSession("B", { state: "idle" });
    const v = view("B", trace[0].params.serial, 2);
    v.queued_turns = [{ turn_id: "q", text: "正在排队" }];
    push("remote://session", v);
  });
  await ready(p, "正在排队");
  assert.ok(await p.getByText("归档到 Cursor", { exact: true }).isDisabled());
  assert.equal((await calls(p, "organize")).length, 0);
  await p.locator(".sheet-backdrop").click({ position: { x: 5, y: 5 } });
  await back(p);
  await p.fill(".search-box input", "");
  await click(p, '[aria-label="Filter"]');
  for (const text of ["本机收藏", "最近访问"]) {
    await p.getByText(text, { exact: true }).click();
    assert.equal(await p.locator(".conv-row").count(), 1);
    await ready(p, "更新模型");
  }
  await p.evaluate(() => updateSession("B", { archived: true }));
  await p.waitForFunction(() => !document.querySelector(".conv-row"));
  await p.getByText("已归档", { exact: true }).click();
  await ready(p, "更新模型");
  await click(p, ".conv-row");
  await ready(p, "pc B 内容");
  await click(p, '[aria-label="More"]');
  await p.getByText("取消归档", { exact: true }).click();
  assert.equal((await calls(p, "organize"))[0].params.value, false);
});

test("Cursor marks require confirmation and a fresh desktop echo", async (t) => {
  const p = await app(t);
  await openB(p);
  await click(p, '[aria-label="More"]');
  await p.getByText("重命名会话", { exact: true }).click();
  await p.fill(".session-rename input", "新的名称");
  await click(p, ".session-rename button:last-child");
  await ready(p, "已提交，等待 Cursor 同步");
  assert.equal(await p.locator(".nav-title").innerText(), "更新模型");
  await p.evaluate(() => updateSession("B", { title: "新的名称" }));
  await ready(p, "新的名称");
  await p.getByText("在 Cursor 置顶", { exact: true }).click();
  await p.evaluate(() => updateSession("B", { pinned: true }));
  await ready(p, "取消 Cursor 置顶");
  await p.getByText("归档到 Cursor", { exact: true }).click();
  assert.equal((await calls(p, "organize")).length, 2);
  await click(p, ".session-confirm .is-danger");
  assert.deepEqual(
    (await calls(p, "organize")).map((t) => [
      t.params.session,
      t.params.change,
      t.params.previous,
      t.params.value,
    ]),
    [
      ["B", "title", "更新模型", "新的名称"],
      ["B", "pinned", false, true],
      ["B", "archived", false, true],
    ],
  );
  await p.evaluate(() => updateSession("B", { archived: true }));
  await ready(p, "取消归档");
  await p.getByText("取消归档", { exact: true }).click();
  await ready(p, "已提交，等待 Cursor 同步");
  await p.evaluate(() => updateSession("B", { archived: false }));
  await ready(p, "归档到 Cursor");
  await p.getByText("取消 Cursor 置顶", { exact: true }).click();
  await ready(p, "已提交，等待 Cursor 同步");
  await p.evaluate(() => updateSession("B", { pinned: false }));
  await ready(p, "在 Cursor 置顶");
  const undo = (await calls(p, "organize")).slice(-2);
  assert.deepEqual(
    undo.map(({ params: p }) => [p.change, p.previous, p.value]),
    [
      ["archived", true, false],
      ["pinned", true, false],
    ],
  );
  await p.evaluate(() => updateSession("B", { pinned: true }));
  assert.ok(await p.getByText("取消 Cursor 置顶", { exact: true }).isEnabled());
});

test("switching from cached pending work requires confirmation and opens the live computer only", async (t) => {
  const p = await app(t);
  await p.evaluate(() => {
    window.cachesByDevice = {
      pc2: {
        synced_ms: Date.now() - 12345,
        state: {
          sessions: [
            {
              session_id: "A",
              client: "cursor",
              title: "第二台电脑的审批",
              state: "awaiting_input",
              pending_approvals: 1,
            },
          ],
        },
      },
    };
  });
  await click(p, ".computer-pill");
  await p.getByText("第二台电脑的审批", { exact: false }).click();
  await p.waitForSelector('[role="dialog"]');
  assert.equal((await calls(p, "open")).length, 0);
  await click(p, '[role="dialog"] .primary-btn');
  await ready(p, "pc2 A 内容");
  assert.equal((await calls(p, "open"))[0].connectionId, 2);
  assert.equal((await calls(p, "answer")).length, 0);
});

test("desktop rename wins and pending or running chats cannot be archived", async (t) => {
  const p = await app(t);
  await openB(p);
  await click(p, '[aria-label="More"]');
  await p.getByText("重命名会话", { exact: true }).click();
  await p.fill(".session-rename input", "from phone");
  await p.evaluate(() => updateSession("B", { title: "desktop", state: "running" }));
  await ready(p, "电脑上的名称已更改");
  assert.ok(await p.locator(".session-rename button:last-child").isDisabled());
  await click(p, ".session-rename button");
  assert.ok(await p.getByText("归档到 Cursor", { exact: true }).isDisabled());
  await p.evaluate(() => {
    updateSession("B", { state: "idle" });
    const v = view("B", trace[0].params.serial, 2);
    v.queued_turns = [{ turn_id: "q", text: "正在排队" }];
    push("remote://session", v);
  });
  await ready(p, "正在排队");
  assert.ok(await p.getByText("归档到 Cursor", { exact: true }).isDisabled());
  assert.equal((await calls(p, "organize")).length, 0);
});

test("finished task retains the last output locally and releases its reader", async (t) => {
  const p = await app(t);
  await p.evaluate(() =>
    updateSession("B", {
      tasks: [{ id: "task", label: "npm test", can_stop: true, since_ms: Date.now(), shell: true }],
    }),
  );
  await openB(p);
  await click(p, ".task-toggle");
  await p.waitForFunction(() => trace.some((t) => t.method === "watchOutput"));
  await p.evaluate(() => {
    const args = trace.find((t) => t.method === "watchOutput").params;
    push("remote://output", {
      ...args,
      connection_id: 1,
      command: "npm test",
      exit: 2,
      updated: Date.now(),
      tail: "compile failed",
      closed: true,
      finished: true,
    });
  });
  await ready(p, "输出已结束");
  await ready(p, "compile failed");
  assert.equal(await p.locator(".task-row .is-danger,.live-output button").count(), 0);
  await p.waitForFunction(() => trace.some((t) => t.method === "unwatchOutput"));
  await click(p, ".task-toggle");
  await click(p, ".task-toggle");
  await ready(p, "compile failed");
  assert.equal((await calls(p, "watchOutput")).length, 1);
  await p.evaluate(() => updateSession("B", { tasks: [] }));
  await ready(p, "上次任务输出");
  await click(p, ".task-recent summary");
  await ready(p, "compile failed");
  assert.equal((await calls(p, "unwatchOutput")).length, 1);
  assert.equal(await p.locator(".task-row").count(), 0);
});

test("resync rotates the view and rejects late full snapshots from the prior reader", async (t) => {
  const p = await app(t);
  await openB(p);
  const serial = (await calls(p, "open"))[0].params.serial;
  await p.evaluate((id) => push("remote://resync", id), serial);
  await p.waitForFunction(() => trace.filter((t) => t.method === "open").length === 2);
  const current = (await calls(p, "open"))[1].params.serial;
  assert.notEqual(current, serial);
  await ready(p, "pc B 内容 " + current);
  await p.evaluate((id) => push("remote://session", view("B", id, 999)), serial);
  await ready(p, "pc B 内容 " + current);
  assert.equal(await p.getByText("pc B 内容 " + serial, { exact: true }).count(), 0);
});
test("Cursor command details are visible and desktop forms have no mobile approve action", async (t) => {
  const p = await app(t);
  await p.setViewportSize({ width: 320, height: 640 });
  await click(p, ".conv-row");
  await ready(p, "运行单元测试");
  await p.evaluate(() => {
    const v = view("A", trace[0].params.serial, 2);
    Object.assign(v.pending_interactions[0], {
      kind: "exec_shell_unsandboxed",
      detail: "npm test\n/client/dev\n" + "a".repeat(300),
    });
    v.pending_interactions.push({
      interaction_id: "form",
      kind: "desktop",
      title: "MCP",
      questions: [],
    });
    push("remote://session", v);
  });
  await ready(p, "在沙箱外运行命令");
  await ready(p, "请在电脑上的 Cursor");
  assert.equal(await p.locator("#approval-form button").count(), 0);
  assert.ok(await p.evaluate(() => document.body.scrollWidth <= innerWidth));
  await p.getByText("仅允许本次", { exact: true }).click();
  assert.equal((await calls(p, "answer"))[0].params.interaction_id, "ask");
  assert.equal((await calls(p, "answer"))[0].params.turn_id, "turnA");
});
test("active work blocks file review and revoking stop support clears its confirmation", async (t) => {
  const p = await app(t);
  await p.evaluate(() => {
    window.work = { id: "w", label: "task", can_stop: true, shell: true, since_ms: Date.now() };
    updateSession("B", { tasks: [work] });
  });
  await openB(p);
  await ready(p, "结束后将重新核对改动");
  assert.ok(await p.locator(".capsule-keep-btn").isDisabled());
  await click(p, ".task-row .is-danger");
  await p.waitForSelector(".session-confirm");
  await p.evaluate(() => updateSession("B", { tasks: [{ ...work, can_stop: false }] }));
  await p.waitForSelector(".session-confirm", { state: "detached" });
  assert.equal((await calls(p, "stopTask")).length, 0);
  await p.evaluate(() => updateSession("B", { tasks: [] }));
  await p.waitForFunction(() => !document.querySelector(".capsule-keep-btn").disabled);
});
test("opening a changed file in the second root shows its contents then returns to a populated directory", async (t) => {
  const p = await app(t);
  await chooseBRoots(p);
  await p.evaluate(() => {
    const base = view;
    window.view = (...a) => {
      const v = base(...a);
      v.file_changes[0].path = "/server/dev/index.ts";
      return v;
    };
  });
  await openB(p);
  await click(p, ".changes-capsule-summary");
  await click(p, ".ac-file-row");
  await p.getByText("查看文件", { exact: true }).first().click();
  await ready(p, "source /server/dev");
  await click(p, ".inchat-head-left button");
  await p.waitForSelector(".file-row");
  assert.deepEqual(
    await p.evaluate(() =>
      fileCalls.filter((x) => x.cmd === "read_workspace_file").map((x) => [x.workspace, x.path]),
    ),
    [["/server/dev", "index.ts"]],
  );
});

test("a later local notification cancels the obsolete computer switch prompt", async (t) => {
  const p = await app(t);
  await p.evaluate(() => push("deep-link://new-url", ["crbyok://session/pc2/A"]));
  await p.waitForSelector('[role="dialog"]');
  await p.evaluate(() => push("deep-link://new-url", ["crbyok://session/pc/B"]));
  await ready(p, "pc B 内容");
  await p.waitForSelector('[role="dialog"]', { state: "detached" });
  assert.equal((await calls(p, "open")).length, 1);
});
test("background work is reachable from home and equal root names retain their paths", async (t) => {
  const p = await app(t);
  await chooseBRoots(p);
  await p.evaluate(() =>
    updateSession("B", {
      tasks: [{ id: "w", label: "work", shell: true, can_stop: false, since_ms: Date.now() }],
    }),
  );
  const row = p.locator(".conv-row").filter({ hasText: "后台任务" });
  await row.waitFor();
  assert.match(await row.innerText(), /\/client\/dev \+ \/server\/dev/);
  await row.click();
  await ready(p, "pc B 内容");
});
test("uncertain sends lock attachments and ignore receipt results from a different chat", async (t) => {
  const p = await app(t);
  await openB(p);
  await p.evaluate(() => {
    window.timeout = true;
    const invoke = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = async (cmd, args) =>
      args?.method === "receipt" ? { session_id: "A", turn_id: "t" } : invoke(cmd, args);
  });
  await p.fill(".composer-input", "keep draft");
  await click(p, ".composer-send");
  await ready(p, "查询发送结果");
  assert.ok(await p.locator(".composer-attach").isDisabled());
  await click(p, ".delivery-warning button");
  await ready(p, "查询发送结果");
  assert.equal(await p.inputValue(".composer-input"), "keep draft");
  assert.equal((await calls(p, "send")).length, 1);
});

test("remote device name follows the system until customized and resets when cleared", async (t) => {
  const p = await app(t);
  const openProfile = async () => {
    await click(p, ".tabbar-item:last-child");
    await click(p, ".profile-card");
  };
  await openProfile();
  assert.equal(await p.inputValue(".text-input"), "山茶的手机");
  await p.fill(".text-input", "我的工作机");
  await click(p, ".primary-btn");
  await p.reload();
  await p.waitForSelector(".conv-row");
  await openProfile();
  assert.equal(await p.inputValue(".text-input"), "我的工作机");
  await p.fill(".text-input", "  ");
  await click(p, ".primary-btn");
  await click(p, ".profile-card");
  assert.equal(await p.inputValue(".text-input"), "山茶的手机");
});
