// Run from the repository root. Only dedicated benchmark builds and fresh roots.
import { createHash, randomBytes } from "node:crypto";
import { spawn, execFileSync } from "node:child_process";
import { once } from "node:events";
import {
  appendFileSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  realpathSync,
  statfsSync,
  statSync,
  existsSync,
  cpSync,
} from "node:fs";
import { join, isAbsolute, dirname } from "node:path";
import { parseArgs, stripVTControlCharacters } from "node:util";
import { setTimeout as sleep } from "node:timers/promises";
import { DatabaseSync } from "node:sqlite";
import assert from "node:assert/strict";
const flags = [
  "binary",
  "baseline",
  "root",
  "runs",
  "sizes-gb",
  "profiles",
  "mode",
  "cache",
  "output",
  "generator",
  "hold-ms",
  "kind",
];
const { values: args } = parseArgs({
  options: Object.fromEntries(flags.map((key) => [key, { type: "string" }])),
});
const {
  root,
  mode = "standard",
  cache = "warm",
  profiles = "chunks",
  kind = "desktop",
} = args;
const runs = Number(args.runs ?? 30),
  output = args.output ?? root;
assert(
  isAbsolute(root) && isAbsolute(output) && readdirSync(root).length === 0,
);
assert(
  ["standard", "lite"].includes(mode) &&
    cache === "warm" &&
    Number.isSafeInteger(runs) &&
    runs > 0,
);
assert(["desktop", "server"].includes(kind));
mkdirSync(output, { recursive: true });
const generated = readFileSync(
  new URL("../src/api/generated.ts", import.meta.url),
  "utf8",
);
const constant = (key) =>
  JSON.parse(
    generated.match(new RegExp("export const " + key + " = (.*?) as const"))[1],
  );
const prefix = constant("CONTROL_API_V2_PREFIX");
const builds = [args.binary, args.baseline]
  .filter(Boolean)
  .map((path, index) => {
    const binary = realpathSync(path);
    if (kind === "desktop" && process.platform === "darwin") {
      const plist = join(dirname(binary), "../Info.plist");
      assert.equal(
        execFileSync(
          "/usr/libexec/PlistBuddy",
          ["-c", "Print :CFBundleIdentifier", plist],
          { encoding: "utf8" },
        ).trim(),
        "dev.crbyok.startupbench",
      );
    } else
      assert(
        binary.endsWith(
          "crbyok-" +
            kind +
            "-startupbench" +
            (process.platform === "win32" ? ".exe" : ""),
        ),
      );
    return {
      binary,
      build: index ? "baseline" : "candidate",
      sha256: createHash("sha256").update(readFileSync(binary)).digest("hex"),
    };
  });
assert(args.binary && builds.length);
const available = (p) => {
  const s = statfsSync(p);
  return s.bavail * s.bsize;
};
const record = (value) =>
  appendFileSync(
    join(output, "startup.jsonl"),
    JSON.stringify({
      platform: process.platform,
      arch: process.arch,
      kind,
      mode,
      ...value,
    }) + "\n",
  );
const instances = new Set();
let failed = false;
async function measure(cfg, dir, manifest, round) {
  const { binary, build, sha256 } = cfg;
  const token = randomBytes(32).toString("hex");
  const env = {
    ...process.env,
    HOME: dir,
    CFFIXED_USER_HOME: dir,
    USERPROFILE: dir,
    APPDATA: dir,
    LOCALAPPDATA: dir,
    XDG_CONFIG_HOME: dir,
    XDG_DATA_HOME: dir,
    CRBYOK_DATA_DIR: dir,
    CRBYOK_RUN_MODE: mode,
    CRBYOK_CONTROL_TOKEN: token,
    CRBYOK_SECRET_VAULT: "memory",
    CRBYOK_LISTEN_ADDR: "127.0.0.1:0",
    CRBYOK_MOLTEN_ENGINE_PATH: join(dir, "none"),
    RUST_LOG:
      "error,crbyok_desktop=debug,crbyok_server::app=debug,crbyok_server::storage=debug",
  };
  for (const key of Object.keys(env))
    if (
      /^CRBYOK_.*DATABASE_URL$/.test(key) ||
      key.startsWith("CRBYOK_CONSOLE_")
    )
      delete env[key];
  const row = { ...manifest, build, sha256, round };
  const anchor = new Date(),
    start = new Date(anchor);
  start.setMonth(start.getMonth() - 1);
  let log = "";
  const t0 = performance.now();
  const ms = () => Math.round((performance.now() - t0) * 10) / 10;
  const child = spawn(binary, [], { env, stdio: "pipe" });
  const exit = once(child, "exit");
  child.stdin.on("error", () => {});
  for (const stream of [child.stdout, child.stderr])
    stream.on("data", (b) => {
      log += stripVTControlCharacters(b.toString());
    });
  try {
    let address;
    while (!(address = log.match(/address=(127\.0\.0\.1:\d+)/)?.[1])) {
      if (ms() > 120000 || child.exitCode !== null || child.signalCode)
        throw Error("no_listener");
      await sleep(2);
    }
    async function get(path, name) {
      const response = await fetch("http://" + address + prefix + "/" + path, {
        headers: { "x-byok-token": token },
        redirect: "error",
        signal: AbortSignal.timeout(30000),
      });
      if (!response.ok) throw Error("http_" + response.status);
      const data = await response.json();
      row[name] = ms();
      return data;
    }
    const meta = await get("meta", "meta");
    const id = meta.backend_instance_id;
    assert(
      meta.control_protocol_version === constant("CONTROL_PROTOCOL_VERSION") &&
        meta.schema_hash === constant("CONTROL_SCHEMA_HASH") &&
        id?.trim() &&
        !instances.has(id),
      "invalid_instance",
    );
    instances.add(id);
    row.t2 = ms();
    const [providers, month] = await Promise.all([
      get("providers", "providers"),
      get(
        "overview?start_ms=" + start.getTime() + "&end_ms=" + anchor.getTime(),
        "month",
      ),
    ]);
    assert(
      providers.items.some((p) => p.id === "synthetic"),
      "provider",
    );
    const n = mode === "lite" ? 0 : 1,
      extra = mode === "lite" ? 0 : manifest.extra;
    const expected = {
      successful_calls: n + extra,
      failed_calls: n,
      llm_calls: 2 * n + extra,
      input_tokens: 14 * n + extra,
      cache_read_tokens: 3 * n,
      cache_write_tokens: n,
      output_tokens: 6 * n + extra,
      prompt_tokens: 18 * n + extra,
      token_usage: 24 * n + 2 * extra,
    };
    for (const [key, value] of Object.entries(expected))
      assert(month.metrics[key] === value, "metrics_" + key);
    for (const key of [
      "input_tokens",
      "cache_read_tokens",
      "cache_write_tokens",
      "output_tokens",
    ])
      assert(
        month.token_usage_series.reduce((s, b) => s + b[key], 0) ===
          expected[key],
        "series_" + key,
      );
    row.t3 = Math.max(row.providers, row.month);
    const [all] = await Promise.all([
      get("overview", "all"),
      get("harness/cursor/status", "cursor"),
      get("remote/status", "remote"),
    ]);
    const historical = mode === "standard" ? manifest.calls - 2 - extra : 0;
    assert.equal(
      all.metrics.llm_calls,
      expected.llm_calls + historical,
      "all_calls",
    );
    assert.equal(
      all.metrics.token_usage,
      expected.token_usage + historical * 2,
      "all_tokens",
    );
    const runtime = join(dir, "storage-v1/runtime/runtime.sqlite3");
    const sample = () => {
      if (process.platform !== "darwin" && process.platform !== "linux") return;
      try {
        const [rssKb, cpuPercent] = execFileSync(
          "ps",
          ["-p", String(child.pid), "-o", "rss=,%cpu="],
          { encoding: "utf8" },
        )
          .trim()
          .split(/\s+/)
          .map(Number);
        (row.resources ??= []).push({
          ms: ms(),
          rssKb,
          cpuPercent,
          wal: existsSync(runtime + "-wal")
            ? statSync(runtime + "-wal").size
            : 0,
        });
      } catch {
        row.resourcesIncomplete = true;
      }
    };
    sample();
    const sampler = setInterval(sample, 1000);
    await sleep(Number(args["hold-ms"] ?? 600));
    clearInterval(sampler);
    if (kind === "server" || build === "baseline") child.kill("SIGTERM");
    else child.stdin.end("quit\n");
    const timer = setTimeout(() => child.kill("SIGKILL"), 12000);
    const [code, signal] = await exit;
    clearTimeout(timer);
    row.shutdown = signal ?? code;
    if (build === "candidate" && code !== 0) throw Error("shutdown");
    row.phases = Object.fromEntries(
      [...log.matchAll(/(?:kind=(\w+) )?phase="(\w+)" elapsed_ms=(\d+)/g)].map(
        ([, k, p, v]) => [(k ?? "") + p, Number(v)],
      ),
    );
    row.fast = log.includes("fast_start=true");
    row.clean = existsSync(
      join(dir, "storage-v1/runtime/runtime.sqlite3.clean"),
    );
    row.backfillPending = /backfill=true/.test(log);
    if (build === "candidate" && mode === "standard" && !row.clean)
      throw Error("missing_clean_exit");
    if (build === "candidate" && mode === "lite" && row.fast)
      throw Error("unexpected_disk_access");
    row.ok = true;
  } catch (e) {
    row.ok = false;
    row.failure = e.message.slice(0, 80);
    failed = true;
    if (child.exitCode === null && !child.signalCode) {
      child.kill("SIGKILL");
      await exit;
    }
  }
  record(row);
  console.log(build, round, row.t3, row.fast, row.failure ?? "");
}
for (const gb of (args["sizes-gb"] ?? "0,1").split(",").map(Number))
  for (const profile of profiles.split(",")) {
    assert(
      [0, 1, 10, 50].includes(gb) &&
        ["chunks", "calls", "dense", "mixed", "conversations"].includes(
          profile,
        ),
    );
    const sample = join(root, profile + "-" + gb);
    const space = {
      samples: gb * 1e9 * builds.length,
      cow: gb * 1e9,
      wal: Math.max(gb * 2e8, 268435456),
      migration: gb * 1e9,
      reserve: 4 * 1024 ** 3,
    };
    const required = Object.values(space).reduce((a, b) => a + b, 0);
    if (available(root) < required || available(output) < 128 * 1024 ** 2) {
      record({
        gb,
        profile,
        space,
        required,
        free: available(root),
        outputFree: available(output),
        status: "insufficient_space",
      });
      continue;
    }
    const dir = join(sample, "synthetic");
    mkdirSync(dir, { recursive: true });
    const generator = args.generator ?? "cargo";
    execFileSync(
      generator,
      args.generator
        ? ["--ignored"]
        : [
            "test",
            "-p",
            "crbyok-server",
            "--test",
            "startup_dataset",
            "--",
            "--ignored",
          ],
      {
        env: {
          ...process.env,
          CRBYOK_DATA_DIR: dir,
          BENCH_PROFILE: profile,
          BENCH_GB: String(gb),
        },
        stdio: "inherit",
      },
    );
    const file = join(dir, "storage-v1/runtime/runtime.sqlite3");
    const db = new DatabaseSync(file, { readOnly: true });
    const stats = db
      .prepare(
        "SELECT page_size,page_count,freelist_count,(SELECT count(*) FROM llm_calls) calls,(SELECT count(*) FROM cas_objects) objects,(SELECT count(*) FROM conversations) conversations FROM pragma_page_size,pragma_page_count,pragma_freelist_count",
      )
      .get();
    db.close();
    record({
      sample: profile + "-" + gb,
      gb,
      profile,
      space,
      stats,
      bytes: statSync(file).size,
    });
    if (builds.length > 1)
      cpSync(dir, join(sample, "baseline"), { recursive: true });
    const manifest = {
      gb,
      profile,
      calls: stats.calls,
      extra: profile === "dense" ? stats.calls - 2 : 0,
    };
    for (let round = 0; round <= runs; round++)
      for (const cfg of round % 2 ? [...builds].reverse() : builds) {
        await measure(
          cfg,
          cfg.build === "baseline" ? join(sample, "baseline") : dir,
          manifest,
          round,
        );
        if (failed && round === 0) process.exit(1);
      }
    record({ gb, profile, freeAfter: available(root) });
  }
if (failed) process.exitCode = 1;
