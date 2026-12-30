import { tr } from "../i18n";
import { useRef, useState, useEffect, type ReactNode } from "react";
import { useLayout } from "./Viewport";
export function Inspector({
  children,
  reveal,
  count,
}: {
  children: ReactNode;
  reveal: number;
  count: number;
}) {
  const layout = useLayout();
  const [hidden, hide] = useState(false);
  useEffect(() => {
    if (reveal || count) hide(false);
  }, [reveal, count]);
  const [open, set] = useState(false);
  useEffect(() => {
    if (reveal && layout !== "desktop") set(true);
  }, [reveal]);
  const dialog = useRef<HTMLDialogElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (layout === "desktop") {
      set(false);
      return;
    }
    if (open) dialog.current?.showModal();
    else dialog.current?.close();
  }, [layout, open]);
  if (layout === "desktop")
    return hidden && !count ? (
      <button className="expand-detail" onClick={() => hide(false)}>
        {tr("详情")}
      </button>
    ) : (
      <section className="inspector" aria-label={tr("操作详情")}>
        <div className="drawer-title">
          <strong>{tr("操作详情")}</strong>
          <button disabled={!!count} onClick={() => hide(true)}>
            {tr("关闭详情")}
          </button>
        </div>
        {children}
      </section>
    );
  return (
    <>
      <button
        className="inspect"
        ref={button}
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={() => set(true)}
      >
        {tr("详情")}
        {count ? " · " + count : ""}
      </button>
      <dialog
        ref={dialog}
        className="inspector"
        aria-label={tr("操作详情")}
        onClose={() => {
          set(false);
          button.current?.focus();
        }}
        onClick={(e) => {
          if (e.target === e.currentTarget) set(false);
        }}
      >
        <div>
          <div className="drawer-title">
            <strong>{tr("操作详情")}</strong>
            <button onClick={() => set(false)}>{tr("关闭详情")}</button>
          </div>
          {open && children}
        </div>
      </dialog>
    </>
  );
}
