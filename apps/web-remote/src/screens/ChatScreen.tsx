import { SessionUsage } from "../components/SessionUsage";
import { OrganizeSession } from "../components/OrganizeSession";
import { activity, eventKey, interactionKey } from "../session/activity";
import { ModelReadback, type Selection } from "../components/ModelReadback";
import { tr } from "../i18n";
import { Inspector } from "../layout/Inspector";
import { ApprovalPanel } from "../components/ApprovalPanel";
import { TaskPanel } from "../components/TaskPanel";
import { FileChanges } from "../components/FileChanges";
import { FileExplorer } from "../components/FileExplorer";
import { encode } from "../connection/protocol";
import { MAX_MESSAGE_BYTES } from "../connection/chunks";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { LinkSessionSummary, LinkTask } from "@crbyok/remote-ui";
import type { Live } from "../connection/state";
import { RemoteError } from "../connection/client";
import { useSession } from "../hooks/useSession";
import { SessionStatus } from "../components/SessionStatus";
import { MessageList } from "../components/MessageList";
import { MessageComposer } from "../components/MessageComposer";
import { blank, type Drafts, type Draft } from "../session/drafts";
import { sendParams } from "../session/operations";
import { confirmed, lookup, type Receipt } from "../session/receipts";
export function ChatScreen({
  live,
  inspect,
  seen,
  interactions,
  watch,
  computer,
  workspace,
  row,
  epoch,
  drafts,
  draftId,
  created,
  firstReceipt,
}: {
  live: Live;
  watch: { current?: LinkTask; epoch?: number };
  inspect: number;
  seen: (id: string, key: string, token?: string) => void;
  interactions: (id: string, token: string) => void;
  computer: string;
  workspace: string;
  row: LinkSessionSummary | null;
  epoch: number;
  drafts: Drafts;
  draftId: string;
  created: (id: string, selection?: Selection) => void;
  firstReceipt?: { selection?: Selection };
}) {
  const { client, snapshot } = live;
  const access = row?.archived
    ? {
        ...live,
        grant: {
          ...live.grant,
          messages: false,
          review: false,
          approvals: false,
        },
      }
    : live;
  const { grant } = access;
  const sid = row?.session_id ?? null;
  const { view, error, retry, earlier } = useSession(client, epoch, sid, true);
  const chat = useRef<HTMLElement>(null);
  const event = row && eventKey(row);
  useEffect(() => {
    if (!row || !view?.hydrated || !event || !chat.current) return;
    const pending = activity(row) === "pending";
    const token =
      pending && view.pending_interactions.length
        ? interactionKey(view.pending_interactions)
        : undefined;
    if (token) interactions(row.session_id, token);
    const root = chat.current;
    let targets: Element[] = [];
    const viewed = new Set<Element>();
    const observer = new IntersectionObserver((entries) => {
      if (document.hidden) return;
      for (const entry of entries) {
        if (
          targets.includes(entry.target) &&
          entry.isIntersecting &&
          entry.intersectionRect.height > 0
        )
          viewed.add(entry.target);
      }
      if (targets.length && targets.every((el) => viewed.has(el)))
        seen(row.session_id, event, token);
    });
    function locate() {
      const next = Array.from(
        root.querySelectorAll(
          pending ? ".approval" : ".messages [data-latest=true]",
        ),
      );
      if (
        next.length === targets.length &&
        next.every((el, i) => el === targets[i])
      )
        return;
      observer.disconnect();
      targets = next;
      viewed.clear();
      targets.forEach((el) => observer.observe(el));
    }
    const nodes = new MutationObserver(locate);
    nodes.observe(root, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ["data-latest"],
    });
    locate();
    return () => {
      nodes.disconnect();
      observer.disconnect();
    };
  }, [
    view?.seq,
    view?.serial,
    view?.hydrated,
    event,
    inspect,
    seen,
    interactions,
  ]);
  const [draft, setDraft] = useState(() => drafts.get(draftId));
  const [last, setLast] = useState<Selection | undefined>(
    firstReceipt?.selection,
  );
  const [notice, setNotice] = useState(firstReceipt ? tr("已送达电脑") : "");
  const [busy, setBusy] = useState(false);
  const [files, explore] = useState(false);
  const [reading, setReading] = useState(false);
  const mounted = useRef(true);
  useLayoutEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const ready = (!sid || !!view?.hydrated) && !error;
  function update(changes: Partial<Draft>) {
    const next = { ...drafts.get(draftId), ...changes };
    if (!mounted.current) return false;
    if (!drafts.save(draftId, next)) {
      setNotice(tr("草稿空间已满，已保留原稿。请先发送其他草稿或移除图片。"));
      return false;
    }
    setDraft(next);
    return true;
  }
  function complete(operation: string, receipt: Receipt) {
    if (!mounted.current || drafts.get(draftId).operation !== operation) return;
    const sent = drafts.get(draftId);
    const selection = sent.model
      ? { model: sent.model, params: sent.params }
      : undefined;
    setLast(selection);
    drafts.clear(draftId);
    setDraft(blank());
    setNotice(tr("已送达电脑"));
    if (!sid) created(receipt.session_id, selection);
  }
  async function check(operation: string) {
    const receipt = await lookup(client, operation, sid);
    if (!mounted.current || drafts.get(draftId).operation !== operation) return;
    if (receipt) complete(operation, receipt);
    else
      setNotice(tr("发送结果待确认。请核对电脑端会话，重启后回执可能已失效。"));
  }
  useEffect(() => {
    const op = drafts.get(draftId).operation;
    if (op) void check(op);
  }, [client, draftId]);
  async function send() {
    if (
      !ready ||
      busy ||
      row?.archived ||
      !grant.messages ||
      reading ||
      document.hidden ||
      drafts.get(draftId).operation
    )
      return;
    const operation = crypto.randomUUID();
    let params;
    try {
      params = sendParams(
        { ...draft, operation },
        snapshot.models,
        workspace,
        epoch,
        row,
        view,
      );
    } catch (e) {
      setNotice(String(e));
      return;
    }
    if (encode(params).length > MAX_MESSAGE_BYTES - 128) {
      setNotice(tr("消息超过 16 MiB，请删除部分图片或缩短消息"));
      return;
    }
    if (!update({ operation, params: params.model_params ?? {} })) return;
    setBusy(true);
    setNotice(
      draft.images?.length ? tr("正在上传图片并发送…") : tr("正在发送…"),
    );
    try {
      const result = await client.request(
        draft.images?.length ? "sendWithImages" : "send",
        params,
      );
      if (confirmed(result, sid)) complete(operation, result);
      else await check(operation);
    } catch (e) {
      if (!mounted.current) return;
      if (
        e instanceof RemoteError &&
        !/unknown|timed out|closed early|decode Cursor|timeout|disconnect|in progress/i.test(
          e.message,
        )
      ) {
        update({ operation: undefined });
        setNotice(e.message);
      } else await check(operation);
    } finally {
      if (mounted.current) setBusy(false);
    }
  }
  async function act(method: string, turn_id: string) {
    if (
      !ready ||
      !sid ||
      row?.archived ||
      !grant.messages ||
      busy ||
      document.hidden ||
      !turn_id
    )
      return;
    setBusy(true);
    try {
      await client.request(method, {
        session: sid,
        epoch,
        serial: view!.serial,
        turn_id,
      });
      setNotice(tr("操作已送达"));
    } catch (e) {
      setNotice(String(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section ref={chat} className="chat">
      <div className="chat-heading">
        <h1>{row?.title || (!sid ? tr("新会话") : tr("未命名会话"))}</h1>
        {row && <SessionStatus row={row} view={view} />}
        {sid && !ready && (
          <p>
            {error ?? tr("正在同步会话…")}{" "}
            <button onClick={retry}>{tr("重新同步")}</button>
          </p>
        )}
        {!sid && (
          <p>
            {grant.messages
              ? tr("首次发送时在电脑上创建会话")
              : tr("此项目暂无会话")}
          </p>
        )}
      </div>
      <MessageList
        client={client}
        workspace={workspace}
        view={view}
        earlier={earlier}
      />
      <Inspector
        reveal={inspect}
        count={
          (view?.pending_interactions.length ?? 0) +
          (row?.tasks?.length ?? 0) +
          (view?.file_changes?.length ?? 0)
        }
      >
        {!!inspect &&
          row &&
          activity(row) === "pending" &&
          ready &&
          view &&
          !view.pending_interactions.length && (
            <p role="status">
              {tr("当前没有可处理的审批，请核对电脑端状态。")}{" "}
              <button onClick={retry}>{tr("重新同步")}</button>
            </p>
          )}
        {view && row && ready && (
          <ApprovalPanel
            live={access}
            view={view}
            epoch={epoch}
            refresh={retry}
            target={[computer, workspace, row.title || row.session_id].join(
              " · ",
            )}
          />
        )}
        <div className="inspector-tools">
          <strong>{tr("项目文件")}</strong>{" "}
          <button onClick={() => explore(!files)}>
            {files ? tr("关闭文件") : tr("浏览文件")}
          </button>
        </div>
        {!files &&
          !view?.pending_interactions.length &&
          !view?.file_changes?.length &&
          !row?.tasks?.length && (
            <div className="empty">
              <strong>{tr("暂无待办")}</strong>
              <p>{tr("审批、任务和文件改动会显示在这里。")}</p>
            </div>
          )}
        {files && (
          <FileExplorer
            client={client}
            workspace={workspace}
            reference={
              grant.messages && !busy && !draft.operation
                ? (path) => {
                    const refs = draft.references ?? [];
                    if (refs.length >= 16) {
                      setNotice(tr("最多引用 16 个文件"));
                      return;
                    }
                    if (
                      !refs.some(
                        (r) => r.path === path && r.workspace === workspace,
                      )
                    )
                      update({ references: [...refs, { path, workspace }] });
                    explore(false);
                  }
                : undefined
            }
          />
        )}
        {view && row && ready && (
          <>
            <TaskPanel
              watch={watch}
              live={access}
              view={view}
              epoch={epoch}
              tasks={row.tasks ?? []}
              key={view.serial}
            />
            <FileChanges
              live={access}
              view={view}
              epoch={epoch}
              tasks={row.tasks?.length ?? 0}
              roots={
                row.workspace_paths?.length ? row.workspace_paths : [workspace]
              }
              refresh={retry}
            />
          </>
        )}
        {live.grant.messages && !busy && row && ready && view && (
          <OrganizeSession
            key={view.serial}
            client={client}
            row={row}
            view={view}
            epoch={epoch}
          />
        )}
        {view?.hydrated && <SessionUsage usage={view.context_usage} />}
        <ModelReadback row={row} last={last} models={snapshot.models} />
      </Inspector>
      <div className="chat-actions">
        {view?.queued_turns?.map((t) => (
          <p key={t.turn_id}>
            {tr("排队中 ·")}
            {t.text}{" "}
            {grant.messages && (
              <button
                disabled={!ready || busy}
                onClick={() => act("cancelQueued", t.turn_id)}
              >
                {tr("取消排队")}
              </button>
            )}
          </p>
        ))}
        {notice && <p aria-live="polite">{notice}</p>}
        {draft.operation && !busy && (
          <div className="actions">
            <button onClick={() => check(draft.operation!)}>
              {tr("查询回执")}
            </button>
            <button
              onClick={() => {
                if (
                  confirm(
                    tr(
                      "请先在电脑核对。解除待确认状态不会重发，手动重复发送可能产生两次请求。",
                    ),
                  )
                ) {
                  update({ operation: undefined });
                  setNotice("");
                }
              }}
            >
              {tr("已核对，恢复编辑")}
            </button>
          </div>
        )}
        {row?.archived ? (
          <small>{tr("会话已归档，请先恢复会话。")}</small>
        ) : grant.messages ? (
          <MessageComposer
            client={client}
            reading={setReading}
            draft={draft}
            update={update}
            row={row}
            models={snapshot.models}
            view={view}
            disabled={!ready || busy || reading}
            send={send}
            stop={() => act("stop", view?.active_turn_id ?? "")}
          />
        ) : (
          <small>{tr("当前授权仅允许查看消息")}</small>
        )}
      </div>
    </section>
  );
}
