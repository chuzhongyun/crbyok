import { useMemo, useState } from "react";
import type { LinkModelOption, LinkModelParams } from "../bridge";
import type { Strings } from "../i18n/strings";

interface ModelParamSheetProps {
  open: boolean;
  onClose: () => void;
  models: LinkModelOption[];
  sessionClient: string;
  activeModelId: string;
  modelParams: LinkModelParams;
  strings: Strings;
  onSelectModel: (id: string) => void;
  onUpdateParams: (next: LinkModelParams) => void;
}

export function ModelParamSheet({
  open,
  onClose,
  models,
  sessionClient,
  activeModelId,
  modelParams,
  strings,
  onSelectModel,
  onUpdateParams,
}: ModelParamSheetProps) {
  const [section, setSection] = useState<"params" | "models">("params");

  const filteredModels = useMemo(
    () => models.filter((m) => m.clients.length === 0 || m.clients.includes(sessionClient)),
    [models, sessionClient],
  );

  const groupedModels = useMemo(() => {
    const map = new Map<string, LinkModelOption[]>();
    for (const m of filteredModels) {
      const g = m.group || "Models";
      if (!map.has(g)) map.set(g, []);
      map.get(g)!.push(m);
    }
    return Array.from(map.entries());
  }, [filteredModels]);

  const activeModel = useMemo(
    () => filteredModels.find((m) => m.id === activeModelId) ?? null,
    [activeModelId, filteredModels, models],
  );

  if (!open) return null;

  const contextOptions = activeModel?.context_options ?? [];
  const effortOptions = activeModel?.effort_options ?? [];
  const supportsFast = activeModel?.supports_fast === true;
  const currentContext = modelParams.context;
  const currentEffort = modelParams.effort;
  const currentFast = Boolean(modelParams.fast);

  return (
    <div className="sheet-backdrop" onClick={onClose}>
      <div className="sheet" onClick={(e) => e.stopPropagation()}>
        <div className="sheet-handle" />
        <div className="sheet-header">
          <div className="sheet-title-col">
            <strong>{activeModel?.label || strings.chooseModel}</strong>
          </div>
          <button type="button" className="icon-text-btn" onClick={onClose}>
            {strings.done}
          </button>
        </div>

        <div className="segmented">
          <button
            type="button"
            className={section === "params" ? "is-active" : ""}
            onClick={() => setSection("params")}
          >
            {strings.tabParams}
          </button>
          <button
            type="button"
            className={section === "models" ? "is-active" : ""}
            onClick={() => setSection("models")}
          >
            {strings.tabModels}
            {filteredModels.length > 0 ? ` (${filteredModels.length})` : ""}
          </button>
        </div>

        {section === "params" ? (
          <div className="sheet-list sheet-list-tall param-sheet-body">
            {!contextOptions.length && !effortOptions.length && !supportsFast && (
              <button className="sheet-row sheet-row-btn" onClick={() => setSection("models")}>
                {strings.chooseModel}
              </button>
            )}
            <div hidden={!contextOptions.length} className="param-group">
              <div className="param-group-title">{strings.paramContext}</div>
              {contextOptions.map((opt) => {
                const selected = currentContext === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    className={`param-row ${selected ? "is-selected" : ""}`}
                    onClick={() =>
                      onUpdateParams({
                        ...modelParams,
                        context: opt.value,
                      })
                    }
                  >
                    <span>{opt.label}</span>
                    {selected && <span className="check-mark">✓</span>}
                  </button>
                );
              })}
            </div>

            {!!contextOptions.length && !!effortOptions.length && <div className="param-divider" />}
            <div hidden={!effortOptions.length} className="param-group">
              <div className="param-group-title">{strings.paramEffort}</div>
              {effortOptions.map((opt) => {
                const selected = currentEffort === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    className={`param-row ${selected ? "is-selected" : ""}`}
                    onClick={() =>
                      onUpdateParams({
                        ...modelParams,
                        effort: opt.value,
                      })
                    }
                  >
                    <span>{opt.label}</span>
                    {selected && <span className="check-mark">✓</span>}
                  </button>
                );
              })}
            </div>

            {supportsFast && (
              <>
                <div className="param-divider" />
                <div className="param-group">
                  <div className="param-group-title">{strings.paramOptions}</div>
                  <div className="param-row param-row-toggle">
                    <span>{strings.paramFast}</span>
                    <button
                      type="button"
                      role="switch"
                      aria-checked={currentFast}
                      className={`ios-toggle ${currentFast ? "is-on" : ""}`}
                      onClick={() =>
                        onUpdateParams({
                          ...modelParams,
                          fast: !currentFast,
                        })
                      }
                    >
                      <span className="ios-toggle-thumb" />
                    </button>
                  </div>
                </div>
              </>
            )}
          </div>
        ) : (
          <div className="sheet-list sheet-list-tall">
            <button
              type="button"
              className="sheet-row sheet-row-btn"
              onClick={() => {
                onSelectModel("");
                onClose();
              }}
            >
              {strings.inherit}
            </button>
            {groupedModels.map(([group, opts]) => (
              <div key={group} className="model-group">
                <div className="model-group-title">{group}</div>
                {opts.map((m) => {
                  const active = activeModel?.id === m.id;
                  return (
                    <button
                      key={m.id}
                      type="button"
                      className={`sheet-row sheet-row-btn ${active ? "is-selected" : ""}`}
                      onClick={() => {
                        onSelectModel(m.id);
                        setSection("params");
                      }}
                    >
                      <span>{m.label}</span>
                      {active && <span className="check-mark">✓</span>}
                    </button>
                  );
                })}
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
