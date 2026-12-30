import { useEffect, useState, useRef, useLayoutEffect } from "react";
import {
  mobileBridge,
  type LinkSessionSummary,
  type LinkTask,
  type SessionView,
  type TaskOutput,
} from "../bridge";
import type { Strings } from "../i18n/strings";

interface Props {
  session: LinkSessionSummary;
  view: SessionView;
  connection: number;
  epoch: number;
  enabled: boolean;
  busy: boolean;
  strings: Strings;
  stop: (task: LinkTask) => Promise<boolean>;
}
let sequence = 0;
const clock = (ms: number) =>
  new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });

function Tail({ text }: { text: string }) {
  const ref = useRef<HTMLPreElement>(null);
  const follow = useRef(true);
  useLayoutEffect(() => {
    const node = ref.current;
    if (node && follow.current) node.scrollTop = node.scrollHeight;
  }, [text]);
  return (
    <pre
      ref={ref}
      onScroll={(e) => {
        const node = e.currentTarget;
        follow.current = node.scrollHeight - node.scrollTop - node.clientHeight < 24;
      }}
    >
      {text}
    </pre>
  );
}

type Remember = { remember: (value: TaskOutput) => void };
function LiveOutput({
  task,
  session,
  view,
  connection,
  epoch,
  strings: t,
  remember,
  finish,
}: Props & { task: LinkTask; finish: (output: TaskOutput) => void } & Remember) {
  const [data, setData] = useState<TaskOutput>();
  const [error, setError] = useState(false);
  const [retry, setRetry] = useState(0);
  const id = task.id,
    since = task.since_ms,
    serial = view.serial,
    sid = session.session_id;
  useEffect(() => {
    let current = true,
      opened = false;
    setError(false);
    setData(undefined);
    const subscription = String(++sequence);
    const args = { session: sid, serial, epoch, task: id, since, subscription };
    const listener = mobileBridge.listenOutput((v) => {
      if (
        current &&
        v.session === sid &&
        v.connection_id === connection &&
        v.serial === serial &&
        v.task === id &&
        v.subscription === subscription
      ) {
        setData(v);
        remember(v);
        if (v.finished) finish(v);
      }
    });
    void listener
      .then(async () => {
        if (!current) return;
        opened = true;
        await mobileBridge.sessionAction(connection, "watchOutput", args);
      })
      .catch(() => {
        if (current) setError(true);
      });
    return () => {
      current = false;
      void listener.then((fn) => fn()).catch(() => {});
      if (opened) void mobileBridge.sessionAction(connection, "unwatchOutput", args).catch(() => {});
    };
  }, [sid, serial, connection, epoch, id, since, retry, remember, finish]);
  return <OutputDetail data={data} strings={t} error={error} retry={() => setRetry((n) => n + 1)} />;
}

function OutputDetail({
  data,
  strings: t,
  error,
  retry,
}: {
  data?: TaskOutput;
  strings: Strings;
  error?: boolean;
  retry?: () => void;
}) {
  return (
    <div className="live-output">
      {data?.command && <code>$ {data.command}</code>}
      {data?.gap && <div role="status">{t.taskGap}</div>}
      <Tail text={data?.tail || (!error && !data?.closed ? t.taskNoOutput : "")} />
      {data && (
        <div className="muted-sm">
          {t.taskUpdated} {clock(data.updated)}{" "}
          {data.exit != null && " · " + t.taskExit + " " + data.exit} {data.reason}
        </div>
      )}
      {retry && (error || data?.closed) && (
        <button className="mini-btn" onClick={retry}>
          {error || data?.failed ? t.taskUnavailable : t.taskClosed} · {t.outputRetry}
        </button>
      )}
    </div>
  );
}

function TaskRow({
  task,
  expanded,
  toggle,
  ...props
}: Props & Remember & { task: LinkTask; expanded: boolean; toggle: () => void }) {
  const { strings: t, enabled, busy, stop } = props;
  const [confirm, setConfirm] = useState(false);
  const [requested, setRequested] = useState(false);
  const [finished, finish] = useState<TaskOutput>();
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!enabled || !task.can_stop) setConfirm(false);
  }, [enabled, task.can_stop]);
  useEffect(() => {
    if (!enabled || finished) return;
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [enabled, finished]);
  return (
    <div className="task-row">
      <div className="task-controls">
        <button
          type="button"
          className="task-toggle"
          disabled={!enabled || !task.shell || task.queued}
          aria-expanded={expanded}
          onClick={toggle}
        >
          <strong>{task.label}</strong>
          <small>
            {finished ? t.taskClosed : task.queued ? t.taskQueue : t.filterRunning} · {t.taskObserved}{" "}
            {Math.max(0, Math.floor(((finished?.updated ?? now) - task.since_ms) / 1000))}
            {t.secUnit} {task.shell && !task.queued ? (expanded ? "⌃" : "⌄") : ""}
          </small>
        </button>
        {!finished && task.can_stop && !confirm && (
          <button
            type="button"
            className="mini-btn is-danger"
            disabled={!enabled || busy || requested}
            onClick={() => setConfirm(true)}
          >
            {requested ? t.taskStopping : t.taskStop}
          </button>
        )}
      </div>
      {!finished && confirm && enabled && task.can_stop && (
        <div className="session-confirm">
          <span>{t.taskConfirm}</span>
          <button className="mini-btn" onClick={() => setConfirm(false)}>
            {t.cancel}
          </button>
          <button
            className="mini-btn is-danger"
            disabled={!enabled || busy}
            onClick={async () => {
              setConfirm(false);
              if (await stop(task)) setRequested(true);
            }}
          >
            {t.taskStop}
          </button>
        </div>
      )}
      {enabled &&
        expanded &&
        (finished ? (
          <OutputDetail data={finished} strings={t} />
        ) : (
          <LiveOutput {...props} task={task} finish={finish} />
        ))}
    </div>
  );
}

export function TaskPanel(props: Props) {
  const { strings: t, view, session } = props;
  const tasks = session.tasks ?? [];
  const [saved, remember] = useState<TaskOutput>();
  const ended = saved && !tasks.some((task) => task.id === saved.task) ? saved : undefined;
  const [selected, setSelected] = useState("");
  const last = [...view.items].reverse().find((item) => item.kind === "tool" && item.name === "shell");
  if (!tasks.length && !last && !ended) return null;
  return (
    <div className="task-panel">
      {tasks.length > 0 && (
        <div className="task-label">
          {t.taskTitle} · {tasks.length}
        </div>
      )}
      {tasks.map((task) => {
        const key = JSON.stringify([task.id, task.since_ms]);
        return (
          <TaskRow
            {...props}
            remember={remember}
            task={task}
            key={key}
            expanded={selected === key && task.shell && !task.queued}
            toggle={() => setSelected(selected === key ? "" : key)}
          />
        );
      })}
      {ended && (
        <details className="task-recent">
          <summary>
            {t.lastTaskResult} · {ended.command || ended.task} · {clock(ended.updated)}
            {ended.exit != null && " · " + t.taskExit + " " + ended.exit}
          </summary>
          <Tail text={ended.tail} />
        </details>
      )}
      {last?.kind === "tool" && (
        <details className="task-recent" key={last.id} open={last.status === "failed"}>
          <summary>
            {t.lastCommand} ·{" "}
            {last.status === "failed"
              ? t.toolFailed
              : last.status === "running"
                ? t.filterRunning
                : last.status === "completed"
                  ? t.done
                  : last.status}
            {last.duration_ms != null && " · " + (last.duration_ms / 1000).toFixed(1) + t.secUnit}
            {session.updated_at_ms > 0 && " · " + t.sessionUpdated + " " + clock(session.updated_at_ms)}
            <code>{last.output.split("\n")[0] || last.title}</code>
          </summary>
          <Tail text={last.output.slice(-2000)} />
        </details>
      )}
    </div>
  );
}
