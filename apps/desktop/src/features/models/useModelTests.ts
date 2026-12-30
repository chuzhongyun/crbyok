import { useRef, useState } from "react";
import { useMessage } from "../../ui/message";
import { useCancelModelTest, useModelTest } from "../../api/models";
import type { ModelTestState } from "./ModelTestResult";

export function useModelTests() {
  const message = useMessage();
  const modelTestRequest = useModelTest();
  const cancelTestRequest = useCancelModelTest();
  const [testingIds, setTestingIds] = useState<Set<string>>(() => new Set());
  const [testResults, setTestResults] = useState<Map<string, ModelTestState>>(() => new Map());
  const activeTests = useRef(
    new Map<string, { testId: string; controller: AbortController; cancelling: boolean }>(),
  );

  const cancelModelTest = async (modelId: string) => {
    const active = activeTests.current.get(modelId);
    if (!active || active.cancelling) return;
    active.cancelling = true;
    active.controller.abort();
    try {
      await cancelTestRequest.mutateAsync({ modelId, testId: active.testId });
    } catch (cause) {
      message(t("取消测试失败：{error}", { error: cause instanceof Error ? cause.message : String(cause) }), { duration: 5000 });
    }
  };

  const testModel = async (
    model: { id: string; display_name: string },
    notify = true,
  ): Promise<"success" | "failure" | "cancelled"> => {
    if (activeTests.current.has(model.id)) {
      await cancelModelTest(model.id);
      return "cancelled";
    }
    const active = { testId: crypto.randomUUID(), controller: new AbortController(), cancelling: false };
    activeTests.current.set(model.id, active);
    setTestingIds((current) => new Set(current).add(model.id));
    try {
      const result = await modelTestRequest.mutateAsync({
        id: model.id,
        testId: active.testId,
        signal: active.controller.signal,
      });
      setTestResults((current) => new Map(current).set(model.id, { status: "success", result }));
      if (notify) {
        message(t("模型 {model} 连通性测试成功（{duration} ms）", {
          model: model.display_name,
          duration: result.duration_ms,
        }));
      }
      return "success";
    } catch (cause) {
      if (active.cancelling || active.controller.signal.aborted) {
        setTestResults((current) => new Map(current).set(model.id, { status: "cancelled" }));
        return "cancelled";
      }
      const error = cause instanceof Error ? cause.message : String(cause);
      setTestResults((current) => new Map(current).set(model.id, { status: "error", error }));
      if (notify) message(t("连通性测试失败：{error}", { error }), { duration: 5000 });
      return "failure";
    } finally {
      if (activeTests.current.get(model.id) === active) activeTests.current.delete(model.id);
      setTestingIds((current) => {
        const next = new Set(current);
        next.delete(model.id);
        return next;
      });
    }
  };

  const testModelsBatch = async (targets: Array<{ id: string; display_name: string }>) => {
    if (targets.length === 0) return;
    const results = await Promise.all(targets.map((model) => testModel(model, false)));
    const successful = results.filter((r) => r === "success").length;
    const failed = results.filter((r) => r === "failure").length;
    const cancelled = results.filter((r) => r === "cancelled").length;
    message(
      cancelled > 0
        ? t("连通性测试已取消：成功 {successful}，失败 {failed}", { successful, failed })
        : failed === 0
          ? t("全部 {count} 个模型连通性测试成功", { count: targets.length })
          : t("连通性测试完成：成功 {successful}，失败 {failed}", { successful, failed }),
      { duration: failed === 0 && cancelled === 0 ? 2400 : 5000 },
    );
  };

  const cancelModelsBatch = async (modelIds: string[]) => {
    await Promise.all(
      modelIds
        .filter((id) => activeTests.current.has(id))
        .map((id) => cancelModelTest(id)),
    );
  };

  return { testingIds, testResults, testModel, testModelsBatch, cancelModelsBatch };
}
