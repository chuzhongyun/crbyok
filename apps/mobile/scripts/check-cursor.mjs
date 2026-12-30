// Local developer check only. The version range shown to users is independent of this comparison.
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import assert from "node:assert/strict";

const root = process.argv[2] || "/Applications/Cursor.app/Contents/Resources/app";
const version = JSON.parse(readFileSync(join(root, "package.json"), "utf8")).version;
const dir = join(root, "extensions/cursor-agent-host/dist");
const proto = readFileSync(new URL("../../../protocols/cursor/agent_v1.proto", import.meta.url), "utf8");
const host = readFileSync(join(dir, "main.js"), "utf8");
const methods = [
  "WatchSessions",
  "AttachSession",
  "WatchSessionInteractions",
  "RespondToInteraction",
  "CreateSession",
  "SendMessage",
  "InterruptTurn",
  "CancelQueuedTurn",
  "WatchSessionBackgroundWork",
  "WatchAgentHostSessionShellOutput",
  "AbortBackgroundWork",
  "SetSessionArchived",
  "SetSessionPinned",
  "SetSessionTitle",
];
const service = readdirSync(dir)
  .filter((f) => f.endsWith(".js"))
  .map((f) => readFileSync(join(dir, f), "utf8"))
  .find((s) => s.includes('name:"WatchSessionBackgroundWork"'));
assert.ok(service, "AgentHostService descriptor missing. Check the installed Cursor build.");
const definitions = new Map([...host.matchAll(/return\["(\w+)\|([^"]+)"/g)].map((m) => [m[1], m[2]]));
const shapes = new Set([
  "AgentHostSession",
  "AgentHostTurnStarted",
  "AgentHostTurnSettled",
  "AgentHostPendingInteraction",
  "AgentHostTurnAwaitingInput",
  "AgentHostApprovalRequest",
  "AgentHostApprovalOperation",
  "AgentHostApprovalWriteDetails",
  "AgentHostApprovalReadDetails",
  "AgentHostApprovalShellDetails",
  "AgentHostApprovalDeleteDetails",
  "AgentHostApprovalMcpDetails",
  "AgentHostApprovalResult",
  "AgentHostMcpElicitationRequest",
  "AgentHostInteractionResolved",
  "AgentHostWorkspace",
  "AgentHostSessionMarks",
  "AgentHostBackgroundWork",
  "AgentHostSessionBackgroundWorkSnapshot",
  "AgentHostSessionBackgroundWorkState",
  "AgentHostShellOutputSnapshot",
  "AgentHostShellOutputChunk",
  "AgentHostShellLifecycle",
]);
for (const method of methods) {
  const rpc = proto.match(new RegExp("rpc " + method + "\\((\\w+)\\) returns \\((stream )?(\\w+)\\)"));
  assert.ok(rpc, method);
  const descriptor = service.split('name:"' + method + '"')[1]?.split("}")[0];
  assert.ok(
    descriptor?.includes("kind:" + (rpc[2] ? 1 : 0)),
    method + " missing or wrong streaming mode",
  );
  shapes.add(rpc[1]);
  if (!new RegExp("message " + rpc[3] + " \\{\\s*\\}").test(proto)) shapes.add(rpc[3]);
}
const wire = {
  string: "9",
  bool: "8",
  uint64: "4",
  int64: "3",
  int32: "5",
  bytes: "12",
  "map<string, string>": "9,9",
};
const enums = [
  "AgentHostSessionStatus",
  "AgentHostInteractionResponseStatus",
  "AgentHostBackgroundWorkKind",
  "AgentHostBackgroundWorkState",
  "AgentHostTurnOutcome",
  "AgentHostShellLifecycleState",
];
let values = 0;
for (const name of enums) {
  const list = host.split('"' + name + '",')[1]?.match(/^\[\[.*?\]\]/)?.[0];
  const spec = proto.split("enum " + name + " {")[1]?.split("}")[0];
  assert.ok(list && spec, "Missing " + name);
  const actual = new Map(JSON.parse(list));
  const prefix = name.replace(/([a-z])([A-Z])/g, "$1_$2").toUpperCase() + "_";
  for (const [, label, n] of spec.matchAll(/(\w+)\s*=\s*(\d+)\s*;/g)) {
    assert.equal(prefix + actual.get(Number(n)), label, name + "." + label);
    values++;
  }
}
let fields = 0;
for (const name of shapes) {
  const body = proto.match(new RegExp("message " + name + " \\{((?:[^{}]|\\{[^{}]*\\})*)\\}"))?.[1];
  const desc = definitions.get(name);
  assert.ok(body && desc, "Missing " + name);
  const fieldsInHost = new Map(
    desc.split("|").map((row) => {
      const [id, key, kind] = row.split(" ");
      return [key, [Number(id), kind]];
    }),
  );
  for (const match of body.matchAll(/(map<string, string>|\w+)\s+(\w+)\s*=\s*(\d+)\s*;/g)) {
    const [, type, field, id] = match;
    const [actual, kind] = fieldsInHost.get(field) ?? [];
    const label = name + "." + field;
    assert.equal(actual, Number(id), label);
    if (wire[type]) assert.equal(kind.replace(/[?*]$/, ""), wire[type], label);
    fields++;
  }
}
console.log(
  "Cursor " +
    version +
    " · " +
    methods.length +
    " RPC modes · " +
    shapes.size +
    " messages · " +
    fields +
    " field numbers · " +
    values +
    " enum values matched",
);
console.log("Static comparison only. Check live permissions and responses on the paired desktop.");
