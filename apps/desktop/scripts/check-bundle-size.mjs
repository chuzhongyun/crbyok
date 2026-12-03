import { lstat, readFile, readdir } from "node:fs/promises";
import { extname, isAbsolute, join, relative, resolve, sep, win32 } from "node:path";
import { fileURLToPath } from "node:url";

export const METRICS = Object.freeze([
  "entryStaticJsBytes",
  "allJsBytes",
  "allCssBytes",
  "allFontBytes",
  "totalRawBytes",
]);

const JS_EXTENSIONS = new Set([".js", ".mjs", ".cjs"]);
const FONT_EXTENSIONS = new Set([".woff", ".woff2", ".ttf", ".otf", ".eot"]);
const LABELS = {
  entryStaticJsBytes: "entry static JS",
  allJsBytes: "all JavaScript",
  allCssBytes: "all CSS",
  allFontBytes: "all fonts",
  totalRawBytes: "total output",
};

function isObject(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

async function readJson(path, description) {
  let source;
  try {
    source = await readFile(path, "utf8");
  } catch (error) {
    throw new Error(`Could not read ${description} at ${path}: ${error.message}`);
  }
  try {
    return JSON.parse(source);
  } catch (error) {
    throw new Error(`Invalid JSON in ${description} at ${path}: ${error.message}`);
  }
}

function outputPath(distDir, file) {
  if (typeof file !== "string" || file.length === 0) {
    throw new Error("Manifest output paths must be non-empty strings");
  }
  if (isAbsolute(file) || win32.isAbsolute(file)) {
    throw new Error(`Manifest output path must be relative: ${file}`);
  }
  const path = resolve(distDir, file);
  const fromDist = relative(distDir, path);
  if (fromDist === ".." || fromDist.startsWith(`..${sep}`) || isAbsolute(fromDist)) {
    throw new Error(`Manifest output path escapes dist: ${file}`);
  }
  return path;
}

async function regularFileSize(path, description) {
  let info;
  try {
    info = await lstat(path);
  } catch (error) {
    throw new Error(`Could not stat ${description} at ${path}: ${error.message}`);
  }
  if (info.isSymbolicLink() || !info.isFile()) {
    throw new Error(`${description} is not a regular file: ${path}`);
  }
  return info.size;
}

function manifestEntryKey(manifest) {
  const candidates = Object.entries(manifest).filter(([key, value]) =>
    isObject(value)
      && value.isEntry === true
      && (key === "index.html" || value.src === "index.html")
  );
  if (candidates.length !== 1) {
    throw new Error(`Expected one index.html entry in the Vite manifest, found ${candidates.length}`);
  }
  return candidates[0][0];
}

async function entryStaticJsBytes(manifest, distDir) {
  const visitedKeys = new Set();
  const outputFiles = new Set();

  function visit(key) {
    if (visitedKeys.has(key)) return;
    const chunk = manifest[key];
    if (!isObject(chunk)) {
      throw new Error(`Manifest import does not exist: ${key}`);
    }
    visitedKeys.add(key);
    if (typeof chunk.file !== "string" || chunk.file.length === 0) {
      throw new Error(`Manifest entry ${key} has no output file`);
    }
    if (!JS_EXTENSIONS.has(extname(chunk.file).toLowerCase())) {
      throw new Error(`Static entry closure contains a non-JavaScript output: ${chunk.file}`);
    }
    outputFiles.add(chunk.file);

    if (chunk.imports !== undefined && !Array.isArray(chunk.imports)) {
      throw new Error(`Manifest imports for ${key} must be an array`);
    }
    for (const importedKey of chunk.imports ?? []) {
      if (typeof importedKey !== "string") {
        throw new Error(`Manifest import keys for ${key} must be strings`);
      }
      visit(importedKey);
    }
  }

  visit(manifestEntryKey(manifest));
  let bytes = 0;
  for (const file of [...outputFiles].sort()) {
    bytes += await regularFileSize(outputPath(distDir, file), `manifest output ${file}`);
  }
  return bytes;
}

async function listOutputFiles(directory, root = directory) {
  let entries;
  try {
    entries = await readdir(directory, { withFileTypes: true });
  } catch (error) {
    throw new Error(`Could not read bundle output at ${directory}: ${error.message}`);
  }

  const files = [];
  for (const entry of entries.sort((left, right) => left.name.localeCompare(right.name))) {
    const path = join(directory, entry.name);
    if (entry.isSymbolicLink()) {
      throw new Error(`Bundle output must not contain symlinks: ${relative(root, path)}`);
    }
    if (entry.isDirectory()) {
      files.push(...await listOutputFiles(path, root));
    } else if (entry.isFile()) {
      files.push(path);
    } else {
      throw new Error(`Bundle output contains a non-regular file: ${relative(root, path)}`);
    }
  }
  return files;
}

export async function collectBundleStats({ distDir, manifestPath = join(distDir, ".vite", "manifest.json") }) {
  const resolvedDist = resolve(distDir);
  const manifest = await readJson(manifestPath, "Vite manifest");
  if (!isObject(manifest)) throw new Error("Vite manifest must be a JSON object");

  const stats = {
    entryStaticJsBytes: await entryStaticJsBytes(manifest, resolvedDist),
    allJsBytes: 0,
    allCssBytes: 0,
    allFontBytes: 0,
    totalRawBytes: 0,
  };

  for (const path of await listOutputFiles(resolvedDist)) {
    const size = await regularFileSize(path, "bundle output");
    const extension = extname(path).toLowerCase();
    stats.totalRawBytes += size;
    if (JS_EXTENSIONS.has(extension)) stats.allJsBytes += size;
    if (extension === ".css") stats.allCssBytes += size;
    if (FONT_EXTENSIONS.has(extension)) stats.allFontBytes += size;
  }

  for (const [metric, value] of Object.entries(stats)) {
    if (!Number.isSafeInteger(value)) throw new Error(`${metric} exceeds JavaScript's safe integer range`);
  }
  return stats;
}

function validateMetricMap(value, name) {
  if (!isObject(value)) throw new Error(`Bundle budget ${name} must be an object`);
  const unknown = Object.keys(value).filter((key) => !METRICS.includes(key));
  const missing = METRICS.filter((key) => !Object.hasOwn(value, key));
  if (unknown.length > 0 || missing.length > 0) {
    throw new Error(
      `Bundle budget ${name} metrics do not match: unknown [${unknown.join(", ")}], missing [${missing.join(", ")}]`,
    );
  }
  for (const metric of METRICS) {
    if (!Number.isSafeInteger(value[metric]) || value[metric] < 0) {
      throw new Error(`Bundle budget ${name}.${metric} must be a non-negative safe integer`);
    }
  }
}

export function validateBudget(budget) {
  if (!isObject(budget)) throw new Error("Bundle budget must be a JSON object");
  const keys = Object.keys(budget).sort();
  if (keys.length !== 2 || keys[0] !== "baseline" || keys[1] !== "limits") {
    throw new Error("Bundle budget must contain exactly baseline and limits");
  }
  validateMetricMap(budget.baseline, "baseline");
  validateMetricMap(budget.limits, "limits");
  for (const metric of METRICS) {
    if (budget.limits[metric] < budget.baseline[metric]) {
      throw new Error(`Bundle budget limit for ${metric} is below its baseline`);
    }
  }
  return budget;
}

export async function readBudget(path) {
  return validateBudget(await readJson(path, "bundle budget"));
}

export function budgetViolations(stats, budget) {
  validateBudget(budget);
  return METRICS.flatMap((metric) => {
    const actual = stats[metric];
    if (!Number.isSafeInteger(actual) || actual < 0) {
      throw new Error(`Bundle statistic ${metric} must be a non-negative safe integer`);
    }
    const limit = budget.limits[metric];
    return actual > limit ? [{ metric, actual, limit, overBy: actual - limit }] : [];
  });
}

function formatBytes(bytes) {
  return `${bytes.toLocaleString("en-US")} B (${(bytes / 1024 / 1024).toFixed(2)} MiB)`;
}

async function main() {
  const desktopDir = fileURLToPath(new URL("../", import.meta.url));
  const stats = await collectBundleStats({ distDir: join(desktopDir, "dist") });
  const budget = await readBudget(join(desktopDir, "bundle-size-budget.json"));

  console.log("Desktop production bundle (raw bytes):");
  for (const metric of METRICS) {
    console.log(
      `  ${LABELS[metric].padEnd(18)} ${formatBytes(stats[metric])}`
      + `; baseline ${formatBytes(budget.baseline[metric])}`
      + `; limit ${formatBytes(budget.limits[metric])}`,
    );
  }

  const violations = budgetViolations(stats, budget);
  if (violations.length > 0) {
    const details = violations.map(({ metric, actual, limit, overBy }) =>
      `${LABELS[metric]} is ${formatBytes(actual)}, ${formatBytes(overBy)} over the ${formatBytes(limit)} limit`
    );
    throw new Error(`Bundle size budget exceeded:\n${details.map((line) => `  - ${line}`).join("\n")}`);
  }
  console.log("Bundle size budget passed.");
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
  });
}
