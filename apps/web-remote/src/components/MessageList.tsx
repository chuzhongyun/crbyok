import { TurnSummary } from "./TurnSummary";
import { DiffViewer } from "./DiffViewer";
import { historyFiles } from "../session/turnSummary";
import type { Client } from "../connection/client";
import { useVirtualizer } from "@tanstack/react-virtual";
import { raster } from "./FilePreview";
import { tr } from "../i18n";
import { useMemo, memo, useLayoutEffect, useRef, useState } from "react";
import Markdown from "react-markdown";
import gfm from "remark-gfm";
import type { LinkSessionItem, SessionView } from "@crbyok/remote-ui";

const Message = memo(function Message({
  item,
  client,
  workspace,
  files,
}: {
  item: LinkSessionItem;
  client: Client;
  workspace: string;
  files?: string[];
  lang: string;
}) {
  const [copied, set] = useState("");
  const text = item.kind === "tool" ? item.output : item.text;
  return (
    <article className={"message " + item.kind}>
      <small>
        {
          {
            assistant: "Cursor",
            user: tr("你"),
            notice: tr("提示"),
            thinking: tr("思考"),
            tool: tr("工具"),
          }[item.kind]
        }
      </small>
      {item.kind === "tool" ? (
        <details>
          <summary>
            {item.title || item.name} · {item.status}
          </summary>
          {item.file_path && <p>{item.file_path}</p>}
          <small>
            {[
              tr("工具执行记录"),
              item.added_lines != null && "+" + item.added_lines,
              item.removed_lines != null && "−" + item.removed_lines,
              item.duration_ms != null && item.duration_ms + " ms",
            ]
              .filter(Boolean)
              .join(" · ")}
          </small>
          {item.diff && <DiffViewer diff={item.diff} />}
          <pre>{item.output}</pre>
        </details>
      ) : item.kind === "thinking" ? (
        <details>
          <summary>{tr("查看思考摘要")}</summary>
          <p>{text}</p>
        </details>
      ) : item.kind === "assistant" ? (
        <Markdown
          remarkPlugins={[gfm]}
          skipHtml
          components={{
            img: () => null,
            a: ({ href, children }) =>
              href && /^https?:\/\//i.test(href) ? (
                <a href={href} rel="noopener noreferrer" target="_blank">
                  {children}
                </a>
              ) : (
                <span>{children}</span>
              ),
          }}
        >
          {text}
        </Markdown>
      ) : (
        <div className="plain">{text}</div>
      )}
      {item.kind === "user" &&
        item.images
          ?.filter((i) => raster(i.mime_type))
          .map((i, n) => (
            <img
              key={n}
              loading="lazy"
              src={"data:" + i.mime_type + ";base64," + i.data_b64}
              alt={tr("预览 ") + (n + 1)}
            />
          ))}
      {item.kind === "assistant" && (
        <TurnSummary
          client={client}
          workspace={workspace}
          data={item.metrics}
          files={files}
        />
      )}
      {!!text && (
        <button
          className="copy"
          onClick={async () => {
            try {
              await navigator.clipboard.writeText(text);
              set(tr("已复制"));
            } catch {
              set(tr("无法复制，请手动选择"));
            }
          }}
        >
          {copied || tr("复制消息")}
        </button>
      )}
    </article>
  );
});
export function MessageList({
  client,
  workspace,
  view,
  earlier,
}: {
  view?: SessionView;
  client: Client;
  workspace: string;
  earlier: () => Promise<void> | undefined;
}) {
  const scroller = useRef<HTMLDivElement>(null),
    follow = useRef(true);
  const anchor = useRef<{ id: string; top: number } | null>(null);
  const [away, setAway] = useState(false);
  const items = view?.items ?? [];
  const files = useMemo(() => historyFiles(items), [items]);
  const virtual = useVirtualizer({
    count: items.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => 136,
    overscan: 6,
    getItemKey: (i) => items[i]?.id ?? i,
  });
  const bottom = () => {
    const el = scroller.current;
    if (el) {
      el.scrollTop = el.scrollHeight;
      follow.current = true;
      setAway(false);
    }
  };
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    if (
      anchor.current &&
      !el.querySelector('[data-item="' + CSS.escape(anchor.current.id) + '"]')
    ) {
      const idx = items.findIndex((item) => item.id === anchor.current?.id);
      if (idx >= 0) virtual.scrollToIndex(idx, { align: "start" });
    }
    if (anchor.current) {
      const target = Array.from(
        el.querySelectorAll<HTMLElement>("[data-item]"),
      ).find((e) => e.dataset.item === anchor.current?.id);
      if (target) {
        el.scrollTop += target.getBoundingClientRect().top - anchor.current.top;
        anchor.current = null;
      }
    } else if (follow.current) bottom();
  }, [view?.seq, view?.serial, virtual.getTotalSize()]);
  return (
    <div className="timeline">
      <div
        className="messages"
        ref={scroller}
        onScroll={(e) => {
          const el = e.currentTarget;
          follow.current =
            el.scrollHeight - el.scrollTop - el.clientHeight < 48;
          setAway(!follow.current);
        }}
      >
        {view?.earlier && (
          <button
            onClick={async () => {
              const el =
                scroller.current?.querySelector<HTMLElement>("[data-item]");
              if (el)
                anchor.current = {
                  id: el.dataset.item!,
                  top: el.getBoundingClientRect().top,
                };
              await earlier();
            }}
          >
            {tr("加载更早的消息")}
          </button>
        )}
        <div style={{ height: virtual.getTotalSize(), position: "relative" }}>
          {virtual.getVirtualItems().map((v) => {
            const i = items[v.index];
            return (
              <div
                key={v.key}
                data-index={v.index}
                data-latest={v.index === items.length - 1}
                data-item={i.id}
                ref={virtual.measureElement}
                style={{
                  position: "absolute",
                  width: "100%",
                  left: 0,
                  top: 0,
                  transform: "translateY(" + v.start + "px)",
                }}
              >
                <Message
                  client={client}
                  workspace={workspace}
                  files={files.get(i.id)}
                  item={i}
                  lang={document.documentElement.lang}
                />
              </div>
            );
          })}
        </div>
      </div>
      {away && (
        <button className="bottom" onClick={bottom}>
          {tr("回到底部 ↓")}
        </button>
      )}
    </div>
  );
}
