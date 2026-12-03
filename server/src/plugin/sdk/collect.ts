import { __descriptor, __getRegisteredPlugin } from "crbyok:plugin";
import { loadOpenCodePlugin } from "./opencode_adapter.ts";

const mode = Deno.args[0] === "--opencode" ? "opencode" : "native";
const entryUrl = mode === "opencode" ? Deno.args[1] : Deno.args[0];
const dataDir = mode === "opencode" ? (Deno.args[2] ?? Deno.cwd()) : "";

if (!entryUrl) throw new Error("plugin entry URL is required");

const definition = mode === "opencode"
  ? await loadOpenCodePlugin(entryUrl, dataDir)
  : (await import(entryUrl), __getRegisteredPlugin());

console.log("CRBYOK_PLUGIN_DEFINITION:" + JSON.stringify(__descriptor(definition)));
