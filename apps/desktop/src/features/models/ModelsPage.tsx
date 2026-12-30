import { usePlugins } from "../../api/plugins";
import { useProviderCatalog } from "../../api/providers";
import { settings, candidates, decision } from "./discovery";
import { ShortcutLink } from "../../shell/Shortcuts";
import { useState } from "react";
import { PageContent } from "../../shell/layout/PageContent";
import { PageActions } from "../../shell/PageActions";
import { Button } from "../../ui/Button";
import { ModelList, SourcePicker } from "./ModelList";
export default function ModelsPage() {
  const catalog = useProviderCatalog(),
    plugins = usePlugins(),
    data = settings(),
    now = Date.now();
  const pending = candidates(catalog.providers, plugins.data ?? []).filter(
    (x) => !x.disabled && data.modes[x.source] !== "silent" && decision(x, data, now) !== "ignored",
  ).length;
  const [open, setOpen] = useState(false);
  return (
    <>
      <PageActions>
        <ShortcutLink to="/discovery">
          {t("新模型")}
          {pending > 0 ? " · " + pending : ""}
        </ShortcutLink>
        <Button size="small" variant="primary" onClick={() => setOpen(true)}>
          {t("添加模型")}
        </Button>
      </PageActions>
      <PageContent
        fixed
        title={t("模型管理")}
        sections={[{ key: "models", estimatedHeight: 500, content: <ModelList /> }]}
      />
      {open && <SourcePicker close={() => setOpen(false)} />}
    </>
  );
}
