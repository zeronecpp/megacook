import { useEffect, useRef, useState } from "react";
import { ImagePlus, Loader2, X, ZoomIn } from "lucide-react";
import { adeApi, primeImagePreviewCache } from "../../api/ade";
import type { ImageAttachment } from "../../types";

const MAX_IMAGE_BYTES = 20 * 1024 * 1024;

function readFileAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") {
        resolve(reader.result);
      } else {
        reject(new Error("无法读取图片数据"));
      }
    };
    reader.onerror = () => reject(new Error("读取图片失败"));
    reader.readAsDataURL(file);
  });
}

export function extractClipboardImages(e: React.ClipboardEvent): File[] {
  const files: File[] = [];
  const items = e.clipboardData?.items;
  if (items) {
    for (let i = 0; i < items.length; i++) {
      const item = items[i];
      if (item.kind === "file" && item.type.startsWith("image/")) {
        const f = item.getAsFile();
        if (f) files.push(f);
      }
    }
  }
  if (files.length === 0 && e.clipboardData?.files?.length) {
    for (let i = 0; i < e.clipboardData.files.length; i++) {
      const f = e.clipboardData.files[i];
      if (f.type.startsWith("image/")) files.push(f);
    }
  }
  return files;
}

export function extractDroppedImages(e: React.DragEvent): File[] {
  const files: File[] = [];
  const dtFiles = e.dataTransfer?.files;
  if (!dtFiles?.length) return files;
  for (let i = 0; i < dtFiles.length; i++) {
    const f = dtFiles[i];
    if (
      f.type.startsWith("image/") ||
      /\.(png|jpe?g|webp|gif|bmp)$/i.test(f.name)
    ) {
      files.push(f);
    }
  }
  return files;
}

export async function uploadImageFiles(files: File[]): Promise<ImageAttachment[]> {
  const saved: ImageAttachment[] = [];
  for (const file of files) {
    if (file.size > MAX_IMAGE_BYTES) {
      throw new Error(`图片「${file.name || "未命名"}」超过 20 MB 限制`);
    }
    const dataUrl = await readFileAsDataUrl(file);
    const mimeType =
      file.type && file.type.startsWith("image/")
        ? file.type
        : dataUrl.match(/^data:([^;]+);base64,/)?.[1] || "image/png";
    const att = await adeApi.saveImageAttachment({
      fileName: file.name || `screenshot.${mimeType.split("/")[1] || "png"}`,
      mimeType,
      dataBase64: dataUrl,
    });
    primeImagePreviewCache(att.path, dataUrl);
    saved.push(att);
  }
  return saved;
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

interface AttachmentThumbnailsProps {
  attachments: ImageAttachment[];
  onRemove?: (id: string) => void;
  compact?: boolean;
}

export function AttachmentThumbnails({
  attachments,
  onRemove,
  compact = false,
}: AttachmentThumbnailsProps) {
  const [srcMap, setSrcMap] = useState<Record<string, string>>({});
  const [lightbox, setLightbox] = useState<{
    src: string;
    name: string;
    sizeBytes: number;
  } | null>(null);

  useEffect(() => {
    let cancelled = false;
    for (const att of attachments) {
      if (srcMap[att.path]) continue;
      void adeApi
        .readImageAttachment(att.path)
        .then((dataUrl) => {
          if (!cancelled && dataUrl) {
            setSrcMap((prev) =>
              prev[att.path] === dataUrl ? prev : { ...prev, [att.path]: dataUrl },
            );
          }
        })
        .catch(() => {
          // Ignore unreadable stale attachment silently
        });
    }
    return () => {
      cancelled = true;
    };
  }, [attachments, srcMap]);

  useEffect(() => {
    if (!lightbox) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        setLightbox(null);
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [lightbox]);

  if (attachments.length === 0) return null;

  const sizeClass = compact ? "h-12 w-12" : "h-16 w-16";

  return (
    <>
      <div className="flex flex-wrap items-center gap-2">
        {attachments.map((att) => {
          const displayName = att.fileName || att.name || "image";
          const src = srcMap[att.path] || (att.path.startsWith("data:") ? att.path : "");
          return (
            <div
              key={att.id}
              className={`group relative overflow-hidden rounded-xl border border-zinc-700/80 bg-zinc-900 ${sizeClass}`}
              title={`${displayName} (${formatBytes(att.sizeBytes)})`}
            >
              {src ? (
                <button
                  type="button"
                  onClick={() =>
                    setLightbox({ src, name: displayName, sizeBytes: att.sizeBytes })
                  }
                  className="block h-full w-full cursor-zoom-in"
                >
                  <img
                    src={src}
                    alt={displayName}
                    className="h-full w-full object-cover transition group-hover:scale-105"
                  />
                  <span className="pointer-events-none absolute inset-0 flex items-center justify-center bg-black/0 opacity-0 transition group-hover:bg-black/35 group-hover:opacity-100">
                    <ZoomIn className="h-3.5 w-3.5 text-white" />
                  </span>
                </button>
              ) : (
                <div className="flex h-full w-full items-center justify-center text-zinc-600">
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                </div>
              )}

              {onRemove && (
                <button
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation();
                    onRemove(att.id);
                  }}
                  title="移除图片"
                  className="absolute right-0.5 top-0.5 flex h-4 w-4 items-center justify-center rounded-full bg-zinc-950/85 text-zinc-300 opacity-0 ring-1 ring-zinc-700 transition hover:bg-rose-600 hover:text-white group-hover:opacity-100"
                >
                  <X className="h-2.5 w-2.5" />
                </button>
              )}
            </div>
          );
        })}
      </div>

      {lightbox && (
        <div
          className="fixed inset-0 z-[80] flex flex-col items-center justify-center bg-black/85 p-6 backdrop-blur-xs"
          onClick={() => setLightbox(null)}
        >
          <div
            className="mb-3 flex w-full max-w-4xl items-center justify-between text-xs text-zinc-300"
            onClick={(e) => e.stopPropagation()}
          >
            <span className="truncate font-mono">
              {lightbox.name} · {formatBytes(lightbox.sizeBytes)}
            </span>
            <button
              type="button"
              onClick={() => setLightbox(null)}
              className="rounded-lg bg-zinc-900 p-1.5 text-zinc-300 ring-1 ring-zinc-700 hover:bg-zinc-800 hover:text-white"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
          <img
            src={lightbox.src}
            alt={lightbox.name}
            onClick={(e) => e.stopPropagation()}
            className="max-h-[82vh] max-w-[90vw] rounded-xl border border-zinc-800 object-contain shadow-2xl"
          />
        </div>
      )}
    </>
  );
}

interface ImagePickButtonProps {
  onUploaded: (attachments: ImageAttachment[]) => void;
  onError?: (msg: string) => void;
  disabled?: boolean;
  label?: string;
}

export function ImagePickButton({
  onUploaded,
  onError,
  disabled = false,
  label,
}: ImagePickButtonProps) {
  const inputRef = useRef<HTMLInputElement | null>(null);
  const [uploading, setUploading] = useState(false);

  const handleFiles = async (fileList: FileList | null) => {
    if (!fileList?.length) return;
    const files = Array.from(fileList);
    setUploading(true);
    try {
      const saved = await uploadImageFiles(files);
      if (saved.length > 0) {
        onUploaded(saved);
      }
    } catch (err) {
      onError?.(err instanceof Error ? err.message : String(err));
    } finally {
      setUploading(false);
      if (inputRef.current) inputRef.current.value = "";
    }
  };

  return (
    <>
      <input
        ref={inputRef}
        type="file"
        accept="image/*"
        multiple
        className="hidden"
        onChange={(e) => void handleFiles(e.target.files)}
      />
      <button
        type="button"
        disabled={disabled || uploading}
        onClick={() => inputRef.current?.click()}
        title="添加图片（也支持在输入框直接 Ctrl+V 粘贴截图或拖拽图片）"
        className="inline-flex items-center gap-1 rounded-lg border border-zinc-800 bg-zinc-900 px-2 py-1 text-[11px] text-zinc-400 transition hover:border-zinc-700 hover:text-zinc-200 disabled:opacity-50"
      >
        {uploading ? (
          <Loader2 className="h-3.5 w-3.5 animate-spin text-sky-400" />
        ) : (
          <ImagePlus className="h-3.5 w-3.5" />
        )}
        {label && <span>{label}</span>}
      </button>
    </>
  );
}
