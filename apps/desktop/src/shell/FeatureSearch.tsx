import { lazy, Suspense, useEffect, useState } from "react";
import { useConnection } from "./ConnectionProvider";
import { Icon } from "../ui/Icon";
import { navSearchIcon } from "../ui/icons";
import styles from "./AppLayout.module.scss";
const Finder = lazy(() => import("./Finder"));
export function FeatureSearch() {
  const [open, setOpen] = useState(false);
  const { instanceId } = useConnection();
  useEffect(() => {
    function handle(e: KeyboardEvent) {
      if (
        e.defaultPrevented ||
        e.isComposing ||
        !(e.metaKey || e.ctrlKey) ||
        e.key.toLowerCase() !== "k" ||
        // Editors can navigate through the draft guard. Blocking dialogs must finish first.
        Array.from(document.querySelectorAll('[aria-modal="true"]')).some(
          (dialog) => !dialog.parentElement?.hasAttribute("data-panel"),
        ) ||
        (e.target instanceof Element && e.target.closest(".monaco-editor"))
      )
        return;
      e.preventDefault();
      setOpen(true);
    }
    document.addEventListener("keydown", handle);
    return () => document.removeEventListener("keydown", handle);
  }, []);
  const label = t("找功能");
  return (
    <>
      <button className={styles.find} aria-label={label} title={label + " · " + (navigator.platform.includes("Mac") ? "⌘ K" : "Ctrl K")} onClick={() => setOpen(true)}>
        <Icon icon={navSearchIcon} size="1.23em" />
        <span>{label}</span>
        <kbd>{navigator.platform.includes("Mac") ? "⌘ K" : "Ctrl K"}</kbd>
      </button>
      {open && (
        <Suspense fallback={null}>
          <Finder key={instanceId} close={() => setOpen(false)} />
        </Suspense>
      )}
    </>
  );
}
