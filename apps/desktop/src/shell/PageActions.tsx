import { createContext, useContext, useEffect, type ReactNode } from "react";
import { createPortal } from "react-dom";

type PageActionsTargets = {
  left: HTMLElement | null;
  right: HTMLElement | null;
  setHidden: (hidden: boolean) => void;
};

export const PageActionsTarget = createContext<PageActionsTargets>({
  left: null,
  right: null,
  setHidden: () => {},
});

export function PageActions({ children, position = "right" }: { children: ReactNode; position?: "left" | "right" }) {
  const targets = useContext(PageActionsTarget);
  const target = targets[position];
  return target ? createPortal(children, target) : null;
}

export function useHidePageActions(hidden: boolean) {
  const { setHidden } = useContext(PageActionsTarget);
  useEffect(() => {
    setHidden(hidden);
    return () => setHidden(false);
  }, [hidden, setHidden]);
}
