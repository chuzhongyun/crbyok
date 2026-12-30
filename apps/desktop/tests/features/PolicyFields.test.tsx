import { useState } from "react";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, it, expect } from "vitest";
import { GatewayField, PolicyFields } from "../../src/features/routing-groups/PolicyFields";
import type { RoutingGroup } from "../../src/api/generated";
import { TooltipProvider } from "../../src/ui/Tooltip";

function Editor() {
  const [group, update] = useState<RoutingGroup>({
    name: "Daily",
    slug: "daily",
    enabled: true,
    entries: ["cursor"],
    members: [{ model_id: "one", enabled: true, destination: "confirmed" }],
  });
  return (
    <TooltipProvider>
      <GatewayField group={group} update={update} />
      <PolicyFields
        group={group}
        update={update}
        options={[
          {
            value: "one",
            label: "One",
            model: "one",
            group: "Test",
            provider: "test",
            accounts: [],
            entries: ["cursor"],
          },
        ]}
      />
      <output>{JSON.stringify(group)}</output>
    </TooltipProvider>
  );
}
const choose = (field: string, name: string) =>
  fireEvent.click(within(screen.getByRole("group", { name: field })).getByRole("button", { name }));
const draft = (): RoutingGroup => JSON.parse(screen.getByRole("status").textContent!);

describe("routing group policy", () => {
  it("uses seconds and minutes, stores milliseconds and clears custom values when switching presets", () => {
    render(<Editor />);
    for (const item of document.querySelectorAll("details")) item.open=true;
    choose("迟迟不出字", "30 秒");
    choose("成员全都忙", "2 分钟");
    choose("被限流时", "排到最后");
    choose("上下文窗口", "最大模型的");
    expect(draft().policy).toMatchObject({
      first_token_ms: 30000,
      wait_ms: 120000,
      rate_limited_last: true,
      largest_context: true,
    });
    choose("迟迟不出字", "自定义");
    fireEvent.change(screen.getByLabelText("等待秒数"), { target: { value: "45" } });
    expect(draft().policy?.first_token_ms).toBe(45000);
    choose("迟迟不出字", "一直等");
    expect(draft().policy?.first_token_ms).toBe(0);
    expect(screen.queryByLabelText("等待秒数")).toBeNull();
  });
  it("keeps external access and classification opt-in, independently of screening and masking", () => {
    render(<Editor />);
    for (const item of document.querySelectorAll("details")) item.open=true;
    choose("脱敏", "始终脱敏");
    choose("审查", "命中即阻断");
    choose("推理档位", "自定义");
    expect(draft().entries).toEqual(["cursor"]);
    expect(draft().policy).toMatchObject({
      always_mask: true,
      review_sensitive: true,
      effort_levels: ["low", "medium", "high", "xhigh", "max"],
    });
    expect(draft().policy?.classifier).toBeUndefined();
    choose("网关密钥", "允许外部 API");
    choose("推理强度", "每轮判断");
    expect(draft().entries).toEqual(["cursor", "external_api"]);
    expect(draft().policy?.classifier).toBe("one");
    choose("推理强度", "按 Agent");
    choose("网关密钥", "关闭");
    expect(draft().entries).toEqual(["cursor"]);
    expect(draft().policy?.classifier).toBe("");
  });
});
