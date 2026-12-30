import { defineProviderPlugin } from "crbyok:plugin";

defineProviderPlugin({
  resources: [{
    type: "account",
    displayName: "Accounts",
    defaultMaxConcurrency: 1,
    add: [{
      type: "form", id: "seed", displayName: "Seed", fields: [],
      async submit() {
        const now = Date.now();
        return ["first", "second"].map((key, i) => ({ key, privateData: {
          _crbyokUsage: {
            fetchedAtMs: now, windows: [{
              remainingPercent: i ? 40 : 80, resetsAt: now + (i ? 3600_000 : 24 * 3600_000),
            }],
          },
        } }));
      },
    }],
    present(r) { return { displayName: r.key }; },
  }],
  providers: [
    {
      id: "pool", providerType: "openai", resourceType: "account", displayName: "Pool",
      models: { async list() { return [{ id: "a/b", displayName: "Demo" }, { id: "alt", displayName: "Alt" }]; } },
      async invoke({ resource, request }, output) {
        const prompt = JSON.stringify(request.messages);
        if (prompt.includes("replay-probe")) {
          const prior = request.messages.find(m => m.role === "assistant");
          const visible = prior?.text === "visible history";
          const secret = prompt.includes("account-only");
          const answer = [resource.key, visible ? "history" : "new", secret ? "private" : "clean"].join("/");
          output.emit({ type: "text-start" });
          output.emit({ type: "text-delta", text: answer });
          output.emit({ type: "text-end" });
          if (!prior) output.emit({ type: "replay-state", providerKind: "demo", value: { token: "account-only" } });
          output.emit({ type: "done", reason: "stop" });
          return { status: "completed" };
        }
        if (prompt.includes("partial")) {
          output.emit({ type: "text-delta", text: "started" });
        }
        if (resource.key === "first" || prompt.includes("exhaust") || prompt.includes("partial")) {
          return { status: "resource-error", message: "limited", patch: {
            state: {status: "cooling", retryAtMs: Date.now() + 60000},
          }};
        }
        if (prompt.includes("run-tool") && request.messages.at(-1)?.role === "user") {
          output.emit({type:"tool-call-start",index:0,callId:"route-tool",name:"read"});
          output.emit({type:"tool-call-arguments-delta",index:0,delta:"{}"});
          output.emit({type:"tool-call-end",index:0});
          output.emit({type:"done",reason:"tool-use"});
          return {status:"completed"};
        }
        output.emit({type: "text-start"});
        output.emit({type: "text-delta", text: resource.privateData.refreshed ? "refreshed" : "second-ok"});
        output.emit({type: "text-end"});
        output.emit({type: "done", reason: "stop"});
        return {status: "completed", patch: {privateData: {refreshed: true}}};
      },
    },
    {
      id: "free", providerType: "openai", displayName: "Free",
      models: { async list() { return [{ id: "free", displayName: "Free" }]; } },
      async invoke(_, output) {
        output.emit({type: "text-start"});
        output.emit({type: "text-delta", text: "free-ok"});
        output.emit({type: "text-end"});
        output.emit({type: "done", reason: "stop"});
        return {status:"completed"};
      },
    },
  ],
});
