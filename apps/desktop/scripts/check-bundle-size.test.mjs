import assert from "node:assert/strict";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";

import {
  METRICS,
  budgetViolations,
  collectBundleStats,
  validateBudget,
} from "./check-bundle-size.mjs";

async function temporaryDirectory(t) {
  const directory = await mkdtemp(join(tmpdir(), "desktop-bundle-size-"));
  t.after(() => rm(directory, { recursive: true, force: true }));
  return directory;
}

async function writeSizedFile(root, path, size) {
  const destination = join(root, path);
  await mkdir(dirname(destination), { recursive: true });
  await writeFile(destination, Buffer.alloc(size, "x"));
}

async function writeManifest(root, manifest) {
  const source = `${JSON.stringify(manifest, null, 2)}\n`;
  const path = join(root, ".vite", "manifest.json");
  await mkdir(dirname(path), { recursive: true });
  await writeFile(path, source);
  return Buffer.byteLength(source);
}

function metricMap(value) {
  return Object.fromEntries(METRICS.map((metric) => [metric, value]));
}

test("collects the static entry closure and extension totals from a temporary fixture", async (t) => {
  const distDir = await temporaryDirectory(t);
  const sizes = {
    "index.html": 10,
    "assets/entry.js": 11,
    "assets/shared.js": 13,
    "assets/dynamic.js": 17,
    "assets/editor-worker.mjs": 19,
    "assets/styles.css": 23,
    "assets/application.ttf": 29,
    "assets/icons.WOFF2": 7,
    "assets/image.png": 31,
  };
  await Promise.all(Object.entries(sizes).map(([path, size]) => writeSizedFile(distDir, path, size)));

  const manifestBytes = await writeManifest(distDir, {
    "index.html": {
      file: "assets/entry.js",
      isEntry: true,
      imports: ["_shared.js"],
      dynamicImports: ["_dynamic.js"],
      css: ["assets/styles.css"],
    },
    "_shared.js": {
      file: "assets/shared.js",
      imports: ["index.html"],
    },
    "_dynamic.js": {
      file: "assets/dynamic.js",
      isDynamicEntry: true,
    },
  });

  assert.deepEqual(await collectBundleStats({ distDir }), {
    entryStaticJsBytes: 24,
    allJsBytes: 60,
    allCssBytes: 23,
    allFontBytes: 36,
    totalRawBytes: Object.values(sizes).reduce((total, size) => total + size, manifestBytes),
  });
});

test("rejects dangling imports and manifest paths outside dist", async (t) => {
  const distDir = await temporaryDirectory(t);
  await writeSizedFile(distDir, "assets/entry.js", 1);
  await writeManifest(distDir, {
    "index.html": { file: "assets/entry.js", isEntry: true, imports: ["_missing.js"] },
  });
  await assert.rejects(() => collectBundleStats({ distDir }), /Manifest import does not exist/);

  await writeManifest(distDir, {
    "index.html": { file: "..\/outside.js", isEntry: true },
  });
  await assert.rejects(() => collectBundleStats({ distDir }), /escapes dist/);
});

test("validates baselines and reports every exceeded limit", () => {
  const budget = validateBudget({
    baseline: metricMap(100),
    limits: metricMap(110),
  });
  assert.deepEqual(budgetViolations(metricMap(110), budget), []);

  const actual = metricMap(100);
  actual.allJsBytes = 111;
  actual.totalRawBytes = 125;
  assert.deepEqual(budgetViolations(actual, budget), [
    { metric: "allJsBytes", actual: 111, limit: 110, overBy: 1 },
    { metric: "totalRawBytes", actual: 125, limit: 110, overBy: 15 },
  ]);

  assert.throws(
    () => validateBudget({ baseline: metricMap(100), limits: { ...metricMap(110), typo: 1 } }),
    /metrics do not match/,
  );
  assert.throws(
    () => validateBudget({ baseline: metricMap(100), limits: { ...metricMap(110), allCssBytes: 99 } }),
    /below its baseline/,
  );
});
