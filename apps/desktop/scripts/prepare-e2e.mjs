import { rmSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

// Every run starts from an empty data root so "the list is empty" and "the
// model survived a restart" mean what the test says they mean.
const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));

for (const directory of [".e2e-data", "test-results", "playwright-report"]) {
  rmSync(path.join(root, directory), { recursive: true, force: true });
}
