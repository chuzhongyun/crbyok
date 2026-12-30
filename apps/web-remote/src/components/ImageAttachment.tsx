import { tr } from "../i18n";
import { useEffect, useRef, useState } from "react";
import type { LinkImageAttachment } from "@crbyok/remote-ui";
import { raster } from "./FilePreview";
const MAX = 6 * 1024 * 1024;
async function encode(file: File): Promise<LinkImageAttachment> {
  if (!raster(file.type) || !file.size || file.size > MAX)
    throw new Error(tr("支持 PNG、JPEG、GIF、WebP，每张最多 6 MiB"));
  const reader = new FileReader();
  const data = await new Promise<string>((resolve, reject) => {
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(new Error(tr("无法读取图片")));
    reader.readAsDataURL(file);
  });
  const img = new Image();
  img.src = data;
  try {
    await img.decode();
  } catch {
    throw new Error(tr("图片无法解码"));
  }
  return {
    mime_type: file.type,
    data_b64: data.split(",")[1],
    width: img.naturalWidth,
    height: img.naturalHeight,
  };
}
export function ImageAttachment({
  images,
  update,
  disabled,
  busy,
}: {
  images: LinkImageAttachment[];
  update: (images: LinkImageAttachment[]) => void;
  disabled: boolean;
  busy: (reading: boolean) => void;
}) {
  const [error, set] = useState("");
  const reading = useRef(false),
    active = useRef(true);
  useEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
    };
  }, []);
  async function add(files: File[]) {
    if (!files.length || disabled || reading.current) return;
    if (images.length + files.length > 4) {
      set(tr("最多选择 4 张图片"));
      return;
    }
    set("");
    reading.current = true;
    busy(true);
    try {
      const all = [...images, ...(await Promise.all(files.map(encode)))];
      if (
        all.reduce((n, i) => n + i.data_b64.length, 0) >
        16 * 1024 * 1024 - 16384
      )
        throw new Error(tr("图片编码后超过消息总大小限制"));
      if (active.current) update(all);
    } catch (e) {
      if (active.current) set(String(e));
    } finally {
      reading.current = false;
      if (active.current) busy(false);
    }
  }
  useEffect(() => {
    function paste(e: ClipboardEvent) {
      if (
        !(e.target instanceof HTMLTextAreaElement) ||
        !e.target.closest(".composer") ||
        !e.clipboardData?.files.length
      )
        return;
      e.preventDefault();
      void add(Array.from(e.clipboardData.files));
    }
    document.addEventListener("paste", paste);
    return () => document.removeEventListener("paste", paste);
  });
  return (
    <>
      <label className="image-input">
        {tr("添加图片")}
        <input
          type="file"
          aria-label={tr("添加图片")}
          multiple
          accept="image/png,image/jpeg,image/webp,image/gif"
          disabled={disabled}
          onChange={(e) => {
            void add(Array.from(e.target.files ?? []));
            e.target.value = "";
          }}
        />
      </label>
      {images.map((i, n) => (
        <button
          key={n}
          type="button"
          disabled={disabled}
          aria-label={tr("移除图片 ") + (n + 1)}
          onClick={() => update(images.filter((_, index) => index !== n))}
        >
          <img
            width={44}
            alt={tr("预览 ") + (n + 1)}
            src={"data:" + i.mime_type + ";base64," + i.data_b64}
          />{" "}
          ×
        </button>
      ))}
      {error && <p role="alert">{error}</p>}
    </>
  );
}
