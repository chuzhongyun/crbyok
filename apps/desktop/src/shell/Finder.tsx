import { useState, useMemo, useRef } from "react";
import { useLocation } from "react-router-dom";
import { useProviderCatalog } from "../api/providers";
import { usePlugins } from "../api/plugins";
import { useRoutingGroups } from "../api/routingGroups";
import { useCursorDisplayName } from "../app/preferences";
import { TextInput } from "../ui/FormControls";
import { Modal } from "../ui/Modal";
import { VirtualList, type VirtualListApi } from "../ui/VirtualList";
import { useDestination } from "../routes/useDestination";
import { ConnectedRegion } from "./ConnectedRegion";
import { useConnection } from "./ConnectionProvider";
import { searchItems, matchItems, type SearchItem } from "./searchItems";
import s from "./AppLayout.module.scss";

type Props = { close: () => void };
export default function Finder({ close }: Props) {
  const cursor = useCursorDisplayName();
  const { kind } = useConnection();
  return (
    <Modal open title={t("找功能")} onClose={close} closeLabel={t("关闭")}>
      {kind === "ready" ? (
        <ConnectedRegion>
          <Directory close={close} />
        </ConnectedRegion>
      ) : (
        <>
          <span>{t("正在连接…")}</span>
          <Matches close={close} items={searchItems(cursor).filter((x) => x.to.startsWith("/settings"))} />
        </>
      )}
    </Modal>
  );
}
function Directory({ close }: Props) {
  const cursor = useCursorDisplayName();
  const { providers } = useProviderCatalog();
  const { data: plugins } = usePlugins();
  const { data: groups } = useRoutingGroups();
  const items = useMemo(
    () => searchItems(cursor, providers, plugins, groups?.items),
    [cursor, providers, plugins, groups],
  );
  return <Matches items={items} close={close} />;
}
function Matches({ items, close }: Props & { items: SearchItem[] }) {
  const [text, setText] = useState("");
  const [index, setIndex] = useState(0);
  const list = useRef<VirtualListApi | null>(null);
  const { pathname } = useLocation();
  const go = useDestination();
  const results = matchItems(items, text, pathname);
  const active = Math.min(index, results.length - 1);
  const select = (item: SearchItem) => {
    close();
    go(item.to);
  };
  return (
    <>
      <TextInput
        aria-label={t("找功能")}
        role="combobox"
        aria-controls="targets"
        aria-expanded
        aria-autocomplete="list"
        aria-activedescendant={active >= 0 ? "result-" + active : undefined}
        placeholder={t("搜索功能、模型或供应商")}
        value={text}
        onChange={(e) => {
          setText(e.target.value);
          setIndex(0);
          list.current?.scrollToTop();
        }}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing || !results.length) return;
          if (e.key === "Enter") {
            e.preventDefault();
            select(results[active]);
            return;
          }
          if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
          e.preventDefault();
          const next = (active + results.length + (e.key === "ArrowDown" ? 1 : -1)) % results.length;
          setIndex(next);
          list.current?.scrollToIndex(next);
        }}
      />
      <div id="targets" role="listbox" aria-label={t("找功能")}>
        <VirtualList
          items={results}
          itemKey={(x, i) => x.to + i}
          estimatedItemHeight={54}
          onReady={(api) => {
            list.current = api;
          }}
          style={{ height: "min(42vh," + Math.max(1, Math.min(results.length, 6)) * 56 + "px)" }}
          empty={<span>{t("没有匹配的结果")}</span>}
        >
          {(item, i) => (
            <button
              role="option"
              tabIndex={-1}
              id={"result-" + i}
              aria-selected={active === i}
              className={s.result}
              onClick={() => select(item)}
            >
              {item.label}
              <small>{item.parent}</small>
            </button>
          )}
        </VirtualList>
      </div>
    </>
  );
}
