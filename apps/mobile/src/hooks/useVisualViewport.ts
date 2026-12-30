import { useEffect } from "react";

/**
 * Keeps `--app-viewport-height` and `--app-viewport-top` synchronized with `window.visualViewport`
 * so iOS 14–18 soft keyboards push the composer cleanly above the keyboard without clipping the
 * bottom mode/model bar.
 */
export function useVisualViewport(): void {
  useEffect(() => {
    const vv = typeof window !== "undefined" ? window.visualViewport : null;
    if (!vv) return;

    const sync = () => {
      const root = document.documentElement;
      root.style.setProperty("--app-viewport-height", `${Math.round(vv.height)}px`);
      root.style.setProperty("--app-viewport-top", `${Math.round(vv.offsetTop)}px`);
    };

    sync();
    vv.addEventListener("resize", sync);
    vv.addEventListener("scroll", sync);
    window.addEventListener("orientationchange", sync);
    return () => {
      vv.removeEventListener("resize", sync);
      vv.removeEventListener("scroll", sync);
      window.removeEventListener("orientationchange", sync);
      document.documentElement.style.removeProperty("--app-viewport-height");
      document.documentElement.style.removeProperty("--app-viewport-top");
    };
  }, []);
}
