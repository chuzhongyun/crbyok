import { TaskLog } from "./TaskLog";
import { tr } from "../i18n";
import { useEffect, useState } from "react";
import type { LinkTask, TaskOutput, SessionView } from "@crbyok/remote-ui";
import type { Live } from "../connection/state";
export function TaskPanel({
  live,
  view,
  epoch,
  tasks,
  watch,
}: {
  live: Live;
  view: SessionView;
  epoch: number;
  tasks: LinkTask[];
  watch: { current?: LinkTask; epoch?: number };
}) {
  const { client, grant } = live;
  const [target, setTarget] = useState<LinkTask | undefined>(() =>
    watch.epoch === epoch
      ? tasks.find(
          (t) =>
            t.shell &&
            !t.queued &&
            t.id === watch.current?.id &&
            t.since_ms === watch.current.since_ms,
        )
      : undefined,
  );
  const [output, show] = useState<TaskOutput>();
  const [notice, note] = useState("");
  const [stopping, setStopping] = useState(false);
  const { serial, session_id: session, hydrated } = view;
  const current = tasks.find(
    (t) => t.id === target?.id && t.since_ms === target.since_ms,
  );
  const task = current?.id,
    since = current?.since_ms;
  useEffect(() => {
    if (!hydrated) return;
    if (!task) {
      watch.current = undefined;
      return;
    }
    const subscription = crypto.randomUUID();
    const request = { task, since, session, serial, epoch, subscription };
    let subscribed = true;
    const off = client.listen((ev, value) => {
      const frame = value as TaskOutput;
      if (
        ev === "output" &&
        frame.subscription === subscription &&
        frame.session === session &&
        frame.task === task &&
        frame.serial === serial
      )
        show({
          ...frame,
          gap: frame.gap || frame.tail.length > 8192,
          connection_id: client.id,
          tail: frame.tail.slice(-8192),
        });
    });
    void client.request("watchOutput", request).catch(() => {
      if (subscribed) note(tr("任务已变化，请刷新会话"));
    });
    return () => {
      subscribed = false;
      off();
      void client.request("unwatchOutput", request).catch(() => {});
    };
  }, [client, epoch, session, serial, task, since, hydrated]);
  async function stop(t: LinkTask) {
    if (
      !hydrated ||
      !grant.messages ||
      !t.can_stop ||
      stopping ||
      document.hidden ||
      !confirm(tr("停止任务「") + t.label + "」？")
    )
      return;
    setStopping(true);
    try {
      await client.request("stopTask", {
        session,
        serial,
        epoch,
        task: t.id,
        since: t.since_ms,
      });
      note(tr("停止请求已送达"));
    } catch {
      note(tr("任务可能已结束，请刷新核对"));
    } finally {
      setStopping(false);
    }
  }
  if (!tasks.length && !target) return null;
  return (
    <section className="panel">
      <h2>{tr("任务")}</h2>
      {tasks.map((t) => (
        <div className="actions" key={JSON.stringify([t.id, t.since_ms])}>
          {t.queued ? tr("排队中") : tr("运行中")} · {t.label}
          {t.shell && !t.queued && (
            <button
              onClick={() => {
                if (t === current) return;
                watch.current = t;
                watch.epoch = epoch;
                setTarget(t);
                show(undefined);
                note("");
              }}
            >
              {tr("查看输出")}
            </button>
          )}
          {grant.messages && t.can_stop && (
            <button disabled={stopping} onClick={() => stop(t)}>
              {tr("停止任务")}
            </button>
          )}
        </div>
      ))}
      {target && (
        <>
          <p>
            {output?.command || target.label} ·{" "}
            {output?.finished
              ? tr("已结束") +
                (output.exit != null ? tr(" · 退出码 ") + output.exit : "")
              : output?.failed
                ? tr("输出失败")
                : output?.closed
                  ? tr("输出已断开")
                  : !task
                    ? tr("任务已移除")
                    : output
                      ? tr("运行中")
                      : tr("正在订阅")}
          </p>
          {output?.gap && <p>{tr("部分输出缺失")}</p>}
          {output && <TaskLog key={output.subscription} tail={output.tail} />}
          <button
            onClick={() => {
              show(undefined);
              watch.current = undefined;
              setTarget(undefined);
            }}
          >
            {tr("关闭输出")}
          </button>
        </>
      )}
      {notice && <p>{notice}</p>}
    </section>
  );
}
