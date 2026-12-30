import { describe, expect, it } from "vitest";
import { apiKeys, instanceKey, sessionMetaKey, topicKey } from "../../src/api/keys";

describe("query keys", () => {
  it("scopes every topic below the backend instance id", () => {
    expect(instanceKey("backend-a")).toEqual(["byok", "backend-a"]);
    expect(topicKey("backend-a", "models")).toEqual(["byok", "backend-a", "models"]);
    expect(apiKeys.models("backend-a")).toEqual(["byok", "backend-a", "models", "list"]);
  });

  it("keeps detail entries below the same topic as their list", () => {
    expect(apiKeys.call("backend-a", "call-1")).toEqual([
      "byok",
      "backend-a",
      "calls",
      "detail",
      "call-1",
    ]);
    expect(apiKeys.callRequest("backend-a", "call-1")).toEqual([
      "byok",
      "backend-a",
      "calls",
      "request",
      "call-1",
    ]);
  });

  it("separates two backends and two connection epochs", () => {
    expect(apiKeys.models("backend-a")).not.toEqual(apiKeys.models("backend-b"));
    expect(sessionMetaKey(1)).not.toEqual(sessionMetaKey(2));
    expect(sessionMetaKey(1).slice(0, 2)).not.toEqual(instanceKey("meta"));
  });

  it("includes the call filters in the list key", () => {
    expect(apiKeys.calls("backend-a", { status: "failed" })).not.toEqual(
      apiKeys.calls("backend-a", { status: "completed" }),
    );
  });
});
