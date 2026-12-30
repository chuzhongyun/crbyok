import { useState, useLayoutEffect } from "react";
import { tr } from "../i18n";

const key = "crbyok.rail.width";
const clamp = (value: number) =>
  Math.min(360, Math.max(210, Math.round(value)));
function saved() {
  try {
    const width = Number(localStorage.getItem(key));
    if (Number.isFinite(width) && width > 0) return clamp(width);
  } catch {
    /* Private browsing */
  }
  return 260;
}
export function RailResize() {
  const [width, resize] = useState(saved);
  useLayoutEffect(() => {
    const root = document.documentElement;
    root.style.setProperty("--rail-width", width + "px");
    return () => {
      root.style.removeProperty("--rail-width");
    };
  }, [width]);
  function commit(value: number) {
    resize(clamp(value));
    try {
      localStorage.setItem(key, String(clamp(value)));
    } catch {
      /* Layout is still usable. */
    }
  }
  return (
    <div
      role="separator"
      aria-orientation="vertical"
      tabIndex={0}
      aria-label={tr("调整侧栏宽度")}
      aria-valuemin={210}
      aria-valuemax={360}
      aria-valuenow={width}
      className="rail-resize"
      onDoubleClick={() => commit(260)}
      onPointerDown={(e) => {
        if (e.button === 0) e.currentTarget.setPointerCapture(e.pointerId);
      }}
      onPointerMove={(e) => {
        if (e.currentTarget.hasPointerCapture(e.pointerId))
          resize(
            clamp(
              e.clientX -
                e.currentTarget.parentElement!.getBoundingClientRect().left,
            ),
          );
      }}
      onLostPointerCapture={() => commit(width)}
      onKeyDown={(e) => {
        const next = (
          {
            ArrowLeft: width - 10,
            ArrowRight: width + 10,
            Home: 210,
            End: 360,
            Enter: 260,
          } as Record<string, number>
        )[e.key];
        if (next) {
          e.preventDefault();
          commit(next);
        }
      }}
    />
  );
}
