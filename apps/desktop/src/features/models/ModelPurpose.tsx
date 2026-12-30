import { SegmentedGroup } from "../../ui/SegmentedGroup";

export function ModelPurpose({ image, onChange, supported = true }: {
  image: boolean;
  onChange: (image: boolean) => void;
  supported?: boolean;
}) {
  return (
    <SegmentedGroup ariaLabel={t("模型用途")}>
      <button type="button" aria-pressed={!image} onClick={() => onChange(false)}>{t("对话模型")}</button>
      <button type="button" disabled={!supported} aria-pressed={image} onClick={() => onChange(true)}>{t("图片生成模型")}</button>
    </SegmentedGroup>
  );
}
