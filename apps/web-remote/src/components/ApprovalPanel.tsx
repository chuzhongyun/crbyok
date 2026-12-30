import { tr } from "../i18n";
import { useState } from "react";
import type { LinkPendingInteraction, SessionView } from "@crbyok/remote-ui";
import type { Live } from "../connection/state";
import { canAnswer } from "../session/permissions";
type Props = {
  live: Live;
  view: SessionView;
  epoch: number;
  target: string;
  refresh: () => void;
};
export function ApprovalPanel(props: Props) {
  return (
    <>
      {props.view.pending_interactions.map((p) => (
        <Approval
          key={JSON.stringify([props.view.serial, p.turn_id, p.interaction_id])}
          {...props}
          p={p}
        />
      ))}
    </>
  );
}
function Approval({
  live,
  view,
  epoch,
  target,
  refresh,
  p,
}: Props & { p: LinkPendingInteraction }) {
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  const [reason, setReason] = useState("");
  const [values, setValues] = useState<
    Map<string, { text: string; ids: string[] }>
  >(new Map());
  const value = (id: string) =>
    values.get(id) ?? { text: "", ids: [] as string[] };
  async function answer(verdict: object) {
    if (!canAnswer(live.grant, view, p) || busy || document.hidden) return;
    setBusy(true);
    try {
      await live.client.request("answer", {
        session: view.session_id,
        serial: view.serial,
        epoch,
        interaction_id: p.interaction_id,
        turn_id: p.turn_id,
        verdict,
      });
      setNote(tr("回答已送达，等待电脑同步"));
    } catch {
      setNote(tr("请求可能已过期或已在其他端处理，请刷新核对。"));
    }
  }
  return (
    <section className="approval panel">
      <h2>{p.title || tr("待确认操作")}</h2>
      <small>
        {target}
        {tr("· 轮次")} {p.turn_id || tr("未知")}
      </small>
      <pre>{p.detail}</pre>
      {p.kind === "desktop" || !p.turn_id ? (
        <p>{tr("此表单需要在电脑上处理")}</p>
      ) : !canAnswer(live.grant, view, p) ? (
        <p>{tr("当前无权操作或轮次已变化，请在电脑端核对。")}</p>
      ) : (
        <fieldset disabled={busy}>
          {p.questions.map((q) => (
            <div key={q.id}>
              <strong>{q.prompt}</strong>
              {q.options.map((o) => (
                <label key={o.id}>
                  <input
                    type={q.allow_multiple ? "checkbox" : "radio"}
                    name={p.interaction_id + q.id}
                    checked={value(q.id).ids.includes(o.id)}
                    onChange={(e) => {
                      const v = value(q.id);
                      const ids = q.allow_multiple
                        ? e.target.checked
                          ? [...v.ids, o.id]
                          : v.ids.filter((id) => id !== o.id)
                        : [o.id];
                      setValues(new Map(values).set(q.id, { ...v, ids }));
                    }}
                  />
                  {o.label}
                </label>
              ))}
              <input
                aria-label={q.prompt}
                placeholder={tr("补充回答")}
                value={value(q.id).text}
                onChange={(e) =>
                  setValues(
                    new Map(values).set(q.id, {
                      ...value(q.id),
                      text: e.target.value,
                    }),
                  )
                }
              />
            </div>
          ))}
          {p.questions.length ? (
            <button
              disabled={p.questions.some(
                (q) => !value(q.id).ids.length && !value(q.id).text.trim(),
              )}
              onClick={() =>
                answer({
                  kind: "answers",
                  answers: p.questions.map((q) => ({
                    question_id: q.id,
                    selected_option_ids: value(q.id).ids,
                    freeform_text: value(q.id).text.trim(),
                  })),
                })
              }
            >
              {tr("提交回答")}
            </button>
          ) : (
            <>
              <input
                placeholder={tr("拒绝原因（选填）")}
                value={reason}
                onChange={(e) => setReason(e.target.value)}
              />
              <div className="actions">
                <button onClick={() => answer({ kind: "reject", reason })}>
                  {tr("拒绝")}
                </button>
                <button
                  className="primary"
                  onClick={() => answer({ kind: "approve" })}
                >
                  {tr("仅允许本次")}
                </button>
              </div>
            </>
          )}
        </fieldset>
      )}
      {note && <p>{note}</p>}
      <button onClick={refresh}>{tr("刷新审批")}</button>
    </section>
  );
}
