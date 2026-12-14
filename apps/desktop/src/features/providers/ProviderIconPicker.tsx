import { autoUpdate, computePosition, flip, offset, shift, size } from "@floating-ui/dom";
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { controlApi } from "../../api/client";
import { useFetchProviderFavicon } from "../../api/providers";
import {
  BRAND_ICONS,
  EMOJI_ICONS,
  PICKER_UI_ICONS,
  SYMBOL_ICONS,
} from "../../shared/utils/providerIcons";
import { Card } from "../../ui/Card";
import { Icon } from "../../ui/Icon";
import { ProviderIcon } from "../../ui/ProviderIcon";
import { TooltipTrigger } from "../../ui/TooltipTrigger";
import { useMessage } from "../../ui/message";
import styles from "./ProviderIconPicker.module.scss";

type PickerTab = "emoji" | "icon" | "brand" | "custom";

function parseFaviconOrigin(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return null;
    const host = parsed.hostname.trim();
    if (!host || (host !== "localhost" && !host.includes("."))) return null;
    return parsed.origin;
  } catch {
    return null;
  }
}

export function ProviderIconCard({
  autoFetchKey,
  icon,
  baseUrl,
  name,
  onChange,
}: {
  autoFetchKey?: string;
  icon: string;
  baseUrl: string;
  name: string;
  onChange: (nextIcon: string) => void;
}) {
  const triggerRef = useRef<HTMLButtonElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const popoverId = useId();
  const message = useMessage();
  const fetchFavicon = useFetchProviderFavicon();
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;

  const lastProviderKeyRef = useRef<string | undefined>(undefined);
  const initialOriginRef = useRef<string | null>(null);
  const lastAutoIconRef = useRef<string | null>(null);
  const attemptedOriginRef = useRef<string | null>(null);
  const userClearedOriginRef = useRef<string | null>(null);

  const [open, setOpen] = useState(false);
  const [tab, setTab] = useState<PickerTab>("brand");
  const [query, setQuery] = useState("");
  const [dragging, setDragging] = useState(false);
  const [position, setPosition] = useState({ left: 0, top: 0, maxHeight: 380 });

  useEffect(() => {
    const origin = parseFaviconOrigin(baseUrl);
    if (lastProviderKeyRef.current !== autoFetchKey) {
      lastProviderKeyRef.current = autoFetchKey;
      initialOriginRef.current = autoFetchKey === "__new__" ? null : origin;
      lastAutoIconRef.current = null;
      attemptedOriginRef.current = null;
      userClearedOriginRef.current = null;
    }
    if (!autoFetchKey || !origin) return;
    if (autoFetchKey !== "__new__" && origin === initialOriginRef.current) return;
    if (origin === attemptedOriginRef.current || origin === userClearedOriginRef.current) return;
    const isAutoManaged = !icon.trim() || (lastAutoIconRef.current !== null && icon === lastAutoIconRef.current);
    if (!isAutoManaged) return;

    let cancelled = false;
    const timer = window.setTimeout(() => {
      attemptedOriginRef.current = origin;
      void controlApi
        .providersFetchFavicon({ base_url: origin })
        .then((response) => {
          if (cancelled || !response.icon) return;
          lastAutoIconRef.current = response.icon;
          onChangeRef.current(response.icon);
        })
        .catch(() => {});
    }, 600);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [autoFetchKey, baseUrl, icon]);

  useLayoutEffect(() => {
    if (!open || !triggerRef.current || !popoverRef.current) return;
    return autoUpdate(triggerRef.current, popoverRef.current, () => {
      void computePosition(triggerRef.current!, popoverRef.current!, {
        placement: "bottom-end",
        middleware: [
          offset(6),
          flip({ padding: 12 }),
          shift({ padding: 12 }),
          size({
            padding: 12,
            apply: ({ availableHeight }) => {
              setPosition((current) => ({
                ...current,
                maxHeight: Math.max(240, Math.min(420, availableHeight)),
              }));
            },
          }),
        ],
      }).then(({ x, y }) => setPosition((current) => ({ ...current, left: x, top: y })));
    });
  }, [open]);

  const close = useCallback(() => {
    setOpen(false);
    triggerRef.current?.focus();
  }, []);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (!triggerRef.current?.contains(target) && !popoverRef.current?.contains(target)) {
        setOpen(false);
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        close();
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [close, open]);

  const needle = query.trim().toLocaleLowerCase();

  const filteredBrands = useMemo(
    () => !needle ? BRAND_ICONS : BRAND_ICONS.filter((item) => (
      item.id.includes(needle)
      || item.label.toLocaleLowerCase().includes(needle)
      || item.keywords.some((kw) => kw.toLocaleLowerCase().includes(needle))
    )),
    [needle],
  );

  const filteredSymbols = useMemo(
    () => !needle ? SYMBOL_ICONS : SYMBOL_ICONS.filter((item) => (
      item.id.includes(needle)
      || item.label.toLocaleLowerCase().includes(needle)
      || item.keywords.some((kw) => kw.toLocaleLowerCase().includes(needle))
    )),
    [needle],
  );

  const filteredEmojis = useMemo(
    () => !needle ? EMOJI_ICONS : EMOJI_ICONS.filter((item) => (
      item.emoji.includes(needle)
      || item.keywords.some((kw) => kw.toLocaleLowerCase().includes(needle))
    )),
    [needle],
  );

  const selectAndClose = (value: string) => {
    lastAutoIconRef.current = null;
    userClearedOriginRef.current = value ? null : parseFaviconOrigin(baseUrl);
    onChange(value);
    close();
  };

  const pickRandom = () => {
    lastAutoIconRef.current = null;
    userClearedOriginRef.current = null;
    if (tab === "emoji" && filteredEmojis.length > 0) {
      const chosen = filteredEmojis[Math.floor(Math.random() * filteredEmojis.length)];
      onChange(`emoji:${chosen.emoji}`);
      return;
    }
    if (tab === "icon" && filteredSymbols.length > 0) {
      const chosen = filteredSymbols[Math.floor(Math.random() * filteredSymbols.length)];
      onChange(`icon:${chosen.id}`);
      return;
    }
    if (filteredBrands.length > 0) {
      const chosen = filteredBrands[Math.floor(Math.random() * filteredBrands.length)];
      onChange(`brand:${chosen.id}`);
    }
  };

  const handleImageFile = async (file: File) => {
    try {
      const dataUrl = await encodeIconFile(file);
      lastAutoIconRef.current = null;
      userClearedOriginRef.current = null;
      onChange(dataUrl);
      close();
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 4000 });
    }
  };

  const handleFetchFavicon = async () => {
    const trimmed = baseUrl.trim();
    if (!trimmed) {
      message(t("请先填写服务器地址，再获取网站图标"));
      return;
    }
    try {
      const response = await fetchFavicon.mutateAsync(trimmed);
      lastAutoIconRef.current = null;
      userClearedOriginRef.current = null;
      onChange(response.icon);
      message(t("已获取网站图标"));
      close();
    } catch (cause) {
      message(t("获取网站图标失败：{error}", {
        error: cause instanceof Error ? cause.message : String(cause),
      }), { duration: 5000 });
    }
  };

  return (
    <>
      <Card className={styles.iconCard}>
        <div className={styles.iconCardText}>
          <div className={styles.iconCardTitle}>{t("图标")}</div>
          <div className={styles.iconCardHint}>
            {t("显示在模型选择器中它的分组标题前；填写服务器地址后默认自动从 URL 获取网站图标，也可手动选择或上传自定义图片。")}
          </div>
        </div>

        <button
          ref={triggerRef}
          type="button"
          className={`${styles.iconTrigger} ${open ? styles.iconTriggerOpen : ""}`}
          aria-label={t("选择供应商图标")}
          aria-haspopup="dialog"
          aria-expanded={open}
          aria-controls={open ? popoverId : undefined}
          onClick={() => setOpen((current) => !current)}
        >
          <ProviderIcon icon={icon} baseUrl={baseUrl} name={name} size="lg" />
        </button>
      </Card>

      {open && createPortal(
        <div
          id={popoverId}
          ref={popoverRef}
          role="dialog"
          aria-label={t("选择供应商图标")}
          className={`${styles.popover} ${dragging ? styles.popoverDragging : ""}`}
          style={{ left: position.left, top: position.top, maxHeight: position.maxHeight }}
          onPointerDown={(event) => event.stopPropagation()}
          onPaste={(event) => {
            const items = event.clipboardData?.items;
            if (!items) return;
            for (const item of items) {
              if (item.type.startsWith("image/")) {
                const file = item.getAsFile();
                if (file) {
                  event.preventDefault();
                  void handleImageFile(file);
                  break;
                }
              }
            }
          }}
          onDragOver={(event) => {
            event.preventDefault();
            setDragging(true);
          }}
          onDragLeave={() => setDragging(false)}
          onDrop={(event) => {
            event.preventDefault();
            setDragging(false);
            const file = event.dataTransfer.files[0];
            if (file) void handleImageFile(file);
          }}
        >
          <div className={styles.tabs} role="tablist">
            {(
              [
                ["emoji", "Emoji"],
                ["icon", t("图标")],
                ["brand", t("品牌")],
                ["custom", t("自定义")],
              ] as const
            ).map(([key, label]) => (
              <button
                key={key}
                type="button"
                role="tab"
                aria-selected={tab === key}
                className={`${styles.tab} ${tab === key ? styles.tabActive : ""}`}
                onClick={() => setTab(key)}
              >
                {label}
              </button>
            ))}
            {icon && (
              <button
                type="button"
                className={styles.resetButton}
                title={t("恢复按 Base URL 自动识别")}
                onClick={() => selectAndClose("")}
              >
                {t("自动")}
              </button>
            )}
          </div>

          <div className={styles.searchRow}>
            <div className={styles.searchBox}>
              <Icon icon={PICKER_UI_ICONS.search} size="1.05em" className={styles.searchIcon} />
              <input
                type="text"
                className={styles.searchInput}
                placeholder={t("搜索…")}
                value={query}
                onChange={(event) => setQuery(event.target.value)}
              />
            </div>
            <TooltipTrigger label={t("随机图标")}>
              <button
                type="button"
                className={styles.shuffleButton}
                aria-label={t("随机图标")}
                onClick={pickRandom}
              >
                <Icon icon={PICKER_UI_ICONS.shuffle} size="1.15em" />
              </button>
            </TooltipTrigger>
          </div>

          <div className={styles.body}>
            {tab === "emoji" && (
              <>
                <div className={styles.sectionLabel}>Emoji</div>
                <div className={styles.grid}>
                  {filteredEmojis.map((item) => {
                    const value = `emoji:${item.emoji}`;
                    return (
                      <button
                        key={item.emoji}
                        type="button"
                        className={`${styles.cell} ${icon === value ? styles.cellActive : ""}`}
                        onClick={() => selectAndClose(value)}
                      >
                        <span className={styles.emojiGlyph}>{item.emoji}</span>
                      </button>
                    );
                  })}
                </div>
              </>
            )}

            {tab === "icon" && (
              <>
                <div className={styles.sectionLabel}>{t("图标")}</div>
                <div className={styles.grid}>
                  {filteredSymbols.map((item) => {
                    const value = `icon:${item.id}`;
                    return (
                      <button
                        key={item.id}
                        type="button"
                        title={item.label}
                        className={`${styles.cell} ${icon === value ? styles.cellActive : ""}`}
                        onClick={() => selectAndClose(value)}
                      >
                        <Icon icon={item.icon} size="1.35em" />
                      </button>
                    );
                  })}
                </div>
              </>
            )}

            {tab === "brand" && (
              <>
                <div className={styles.sectionLabel}>{t("品牌")}</div>
                <div className={styles.grid}>
                  {filteredBrands.map((item) => {
                    const value = `brand:${item.id}`;
                    return (
                      <button
                        key={item.id}
                        type="button"
                        title={item.label}
                        className={`${styles.cell} ${icon === value ? styles.cellActive : ""}`}
                        onClick={() => selectAndClose(value)}
                      >
                        <Icon icon={item.icon} size="1.35em" />
                      </button>
                    );
                  })}
                </div>
              </>
            )}

            {tab === "custom" && (
              <div className={styles.customPanel}>
                <div className={styles.sectionLabel}>{t("已上传")}</div>
                <div className={styles.customActions}>
                  {icon.startsWith("data:image/") && (
                    <div className={`${styles.customTile} ${styles.cellActive}`}>
                      <img src={icon} alt="" className={styles.customThumb} />
                    </div>
                  )}
                  <TooltipTrigger label={t("上传本地图片")}>
                    <button
                      type="button"
                      className={styles.customTile}
                      aria-label={t("上传本地图片")}
                      onClick={() => fileInputRef.current?.click()}
                    >
                      <Icon icon={PICKER_UI_ICONS.plus} size="1.35em" />
                    </button>
                  </TooltipTrigger>
                  <TooltipTrigger label={t("从 Base URL 获取网站图标")}>
                    <button
                      type="button"
                      className={styles.customTile}
                      aria-label={t("从 Base URL 获取网站图标")}
                      disabled={fetchFavicon.isPending}
                      onClick={() => void handleFetchFavicon()}
                    >
                      <Icon icon={PICKER_UI_ICONS.globe} size="1.35em" />
                    </button>
                  </TooltipTrigger>
                </div>
                <input
                  ref={fileInputRef}
                  type="file"
                  accept="image/png,image/jpeg,image/webp,image/gif,image/svg+xml,image/x-icon"
                  className={styles.hiddenInput}
                  onChange={(event) => {
                    const file = event.target.files?.[0];
                    event.target.value = "";
                    if (file) void handleImageFile(file);
                  }}
                />
              </div>
            )}
          </div>

          {tab === "custom" && (
            <div className={styles.customFooter}>
              {t("上传、拖入或粘贴图片：PNG、JPG、WebP、GIF、SVG…")}
            </div>
          )}
        </div>,
        document.body,
      )}
    </>
  );
}

async function encodeIconFile(file: File): Promise<string> {
  if (!file.type.startsWith("image/") && !/\.(png|jpe?g|webp|gif|svg|ico)$/i.test(file.name)) {
    throw new Error(t("请选择 PNG、JPG、WebP、GIF 或 SVG 图片"));
  }
  if (file.type === "image/svg+xml" || file.name.toLowerCase().endsWith(".svg")) {
    const text = await file.text();
    if (text.length > 64 * 1024) {
      throw new Error(t("SVG 图标过大（超过 64 KB）"));
    }
    const base64 = btoa(unescape(encodeURIComponent(text)));
    return `data:image/svg+xml;base64,${base64}`;
  }
  // Resize raster uploads into a crisp 96x96 canvas so stored data URLs stay tiny.
  const rawUrl = await new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(new Error(t("读取图片失败")));
    reader.readAsDataURL(file);
  });
  try {
    const img = await new Promise<HTMLImageElement>((resolve, reject) => {
      const element = new Image();
      element.onload = () => resolve(element);
      element.onerror = () => reject(new Error(t("图片解码失败")));
      element.src = rawUrl;
    });
    const maxDim = 96;
    const scale = Math.min(1, maxDim / Math.max(img.width || 1, img.height || 1));
    const width = Math.max(1, Math.round((img.width || maxDim) * scale));
    const height = Math.max(1, Math.round((img.height || maxDim) * scale));
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext("2d");
    if (!ctx) return rawUrl;
    ctx.drawImage(img, 0, 0, width, height);
    const png = canvas.toDataURL("image/png");
    if (png.length > 120 * 1024) {
      throw new Error(t("图片体积过大，请选择更小的图片"));
    }
    return png;
  } catch {
    if (rawUrl.length > 120 * 1024) {
      throw new Error(t("图片体积过大，请选择更小的图片"));
    }
    return rawUrl;
  }
}
