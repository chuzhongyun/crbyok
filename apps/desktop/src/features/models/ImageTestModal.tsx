import { useState } from "react";
import { useImageGeneration } from "../../api/settings";
import { useI18n } from "../../i18n/store";
import { buildModelSelectOptions } from "../../shared/utils/modelOptions";
import { Modal } from "../../ui/Modal";
import { ModelSelect } from "../../ui/ModelSelect";

export function ImageTestModal({ initialId, onClose, fixed = false }: {
  initialId: string;
  onClose: () => void;
  fixed?: boolean;
}) {
  const { locale } = useI18n();
  const { view, test } = useImageGeneration();
  const [testId, setTestId] = useState(initialId);
  const options = buildModelSelectOptions({
    models: view.data?.models ?? [], pluginImages: view.data?.plugin_models ?? [],
    plugins: [], locale, client: "cursor", includeModelIdInLabel: true,
  });
  const available = options.some((option) => option.value === testId);
  const testDone = test.isSuccess || test.isError;
  return (
      <Modal
        open
        title={t("测试生图")}
        busy={test.isPending}
        onClose={onClose}
        closeLabel={testDone ? t("关闭") : t("取消")}
        submitLabel={t("确认费用并生成")}
        submitDisabled={!available || view.isFetching}
        onSubmit={testDone ? undefined : () => { if (testId && !test.isPending) test.mutate(testId); }}
      >
        <ModelSelect mode="single" label={t("测试模型")} options={options} value={testId} disabled={fixed || test.isPending || testDone} onChange={setTestId} />
        {view.isError && <p role="alert">{view.error.message}</p>}
        {fixed && !available && !view.isFetching && <p role="alert">{t("此模型不可用，请检查供应商、接口地址及 Cursor 权限。")}</p>}
        {test.isIdle && <p>{t("将向所选供应商请求一张树叶测试图，可能产生费用。仅显示预览，不写入项目，也不更改默认模型。")}</p>}
        {test.isPending && <p role="status">{t("正在生成测试图片…")}</p>}
        {test.isError && <p role="alert">{t("测试未完成，请核对供应商是否已计费。")} {test.error.message}</p>}
        {test.data && (
          <figure>
            <img width="256" src={`data:image/png;base64,${test.data.preview}`} alt={t("测试图片预览")} />
            <figcaption>{t("耗时 {ms} 毫秒", { ms: test.data.elapsed_ms })}</figcaption>
          </figure>
        )}
      </Modal>
  );
}
