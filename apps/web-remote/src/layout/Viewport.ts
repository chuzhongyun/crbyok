import { useLayoutEffect, useSyncExternalStore } from "react";
const compact = matchMedia("(max-width: 759px)");
const tablet = matchMedia("(max-width: 1199px)");
function listen(notify: () => void) {
  for (const q of [compact, tablet]) q.addEventListener("change", notify);
  return () => {
    for (const q of [compact, tablet]) q.removeEventListener("change", notify);
  };
}
export function useLayout() {
  return useSyncExternalStore(listen, () =>
    compact.matches ? "phone" : tablet.matches ? "tablet" : "desktop",
  );
}
export function useViewport() {
  useLayoutEffect(() => {
    const v = window.visualViewport;
    if (!v) return;
    function size() {
      if (!v || v.scale !== 1) return;
      document.documentElement.style.setProperty("--height", v.height + "px");
      document.documentElement.style.setProperty("--top", v.offsetTop + "px");
    }
    size();
    v.addEventListener("resize", size);
    v.addEventListener("scroll", size);
    return () => {
      v.removeEventListener("resize", size);
      v.removeEventListener("scroll", size);
    };
  }, []);
}
