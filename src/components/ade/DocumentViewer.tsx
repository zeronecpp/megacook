import { useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  ArrowLeft, BookOpen, Check, CloudDownload, Code2, Copy, Download,
  ExternalLink, File, FolderOpen, Loader2, X,
} from "lucide-react";
import { workbenchApi, type Preview, type ViewerTarget } from "../../api/tauri";
import { MarkdownView } from "./MarkdownView";
import "./DocumentViewer.css";
import { relativeFile, type FileReference } from "./fileReference";

type Page = { target: ViewerTarget; doc: Preview; scroll: number; raw: boolean };
type Action = "download" | "import" | "export" | "thread";
const tool = "inline-flex shrink-0 items-center justify-center gap-1.5 rounded-md px-2.5 py-2 text-xs text-zinc-300 hover:bg-zinc-800 hover:text-zinc-100 disabled:opacity-40";
const sources = {
  local: "项目文件", picked: "本地文件", cached: "会话副本", temp: "临时文件",
  import: "已导入", download: "已下载",
};

function sizeLabel(size: number) {
  return size < 1024 ? size + " B" : size < 1048576
    ? (size / 1024).toFixed(1) + " KB" : (size / 1048576).toFixed(1) + " MB";
}

function Pdf({ data }: { data: string }) {
  const [url, setUrl] = useState("");
  useEffect(() => {
    const bytes = Uint8Array.from(atob(data.slice(data.indexOf(",") + 1)), ch => ch.charCodeAt(0));
    const next = URL.createObjectURL(new Blob([bytes], { type: "application/pdf" }));
    setUrl(next);
    return () => URL.revokeObjectURL(next);
  }, [data]);
  return url ? <iframe title="PDF 预览" className="h-full w-full border-0" src={url} /> : null;
}

function Source({ text, line, column }: { text: string; line?: number; column?: number }) {
  const rows = text.split("\n");
  const i = line ? Math.min(line, rows.length) - 1 : -1;
  const col = (column || 1) - 1;
  return (
    <div className="mc-code-surface flex min-w-max py-5 font-mono text-zinc-200">
      <pre aria-hidden className="select-none border-r border-zinc-800 px-4 text-right text-zinc-500">
        {rows.length <= 50000 ? rows.map((_, n) => n + 1).join("\n") : ""}
      </pre>
      <pre className="flex-1 px-5">{i < 0 ? text : <>
        {i > 0 && rows.slice(0, i).join("\n") + "\n"}
        <span data-location className="bg-sky-500/20 text-sky-100">
          {rows[i].slice(0, col)}<mark className="bg-sky-500/60 text-white">{rows[i][col] || " "}</mark>{rows[i].slice(col + 1)}
        </span>
        {i + 1 < rows.length && "\n" + rows.slice(i + 1).join("\n")}
      </>}</pre>
    </div>
  );
}

function Reader({ page, navigate }: { page: Page; navigate: (file: FileReference) => void }) {
  const { target, doc } = page;
  const [raw, setRaw] = useState(page.raw);
  function changeMode(value: boolean) {
    page.raw = value;
    setRaw(value);
  }
  const [copied, setCopied] = useState(false);
  const [notice, setNotice] = useState("");
  const [outline, setOutline] = useState<{ label: string; depth: number }[]>([]);
  const scroller = useRef<HTMLDivElement>(null);
  const rendered = doc.kind === "markdown" && !raw;
  const headings = () => Array.from(scroller.current?.querySelectorAll("h1,h2,h3,h4") ?? []);
  useLayoutEffect(() => {
    const host = scroller.current!;
    setOutline(rendered ? headings().map(el => ({
      label: el.textContent ?? "", depth: Number(el.tagName[1]),
    })) : []);
    host.scrollTop = page.scroll;
    if (!page.scroll) host.querySelector("[data-location]")?.scrollIntoView({ block: "center" });
    return () => { page.scroll = host.scrollTop; };
  }, [page, rendered]);

  const anchor = (fragment: string) => {
    let name = fragment;
    try { name = decodeURIComponent(fragment); } catch { /* literal % */ }
    const slug = (s: string) => s.trim().toLowerCase().replace(/[^\p{L}\p{N}\s_-]/gu, "").replace(/\s+/g, "-");
    const h = headings().find(el => slug(el.textContent ?? "") === slug(name));
    h?.scrollIntoView({ block: "start" });
  };

  return (
    <>
      <div className="flex items-center gap-2 border-b border-zinc-800 bg-zinc-900/50 px-5 py-2">
        {doc.kind === "markdown" && (
          <div className="flex rounded-lg bg-zinc-950 p-0.5 ring-1 ring-zinc-800">
            <button className={tool + (!raw ? " bg-zinc-800 text-sky-300" : "")} aria-pressed={!raw} onClick={() => changeMode(false)}><BookOpen size={14} />阅读</button>
            <button className={tool + (raw ? " bg-zinc-800 text-sky-300" : "")} aria-pressed={raw} onClick={() => changeMode(true)}><Code2 size={14} />源码</button>
          </div>
        )}
        <span className="ml-1 text-xs text-zinc-400">{sources[doc.source]} · {sizeLabel(doc.size)}</span>
        <div className="flex-1" />
        {(doc.kind === "text" || doc.kind === "markdown") && (
          <button className={tool} onClick={async () => {
            try { await navigator.clipboard.writeText(doc.content ?? ""); }
            catch { setNotice("无法访问剪贴板"); return; }
            setCopied(true);
            window.setTimeout(() => setCopied(false), 1500);
          }}>{copied ? <Check size={14} /> : <Copy size={14} />}{copied ? "已复制" : "复制全文"}</button>
        )}
        <button className={tool} onClick={() => void workbenchApi.openPath(doc.path).catch(e => setNotice(String(e)))}><FolderOpen size={15} />定位文件</button>
        {doc.source !== "picked" && <button className={tool + " bg-sky-500/15 text-sky-300"} onClick={() => void workbenchApi.saveDocument(doc.path).catch(e => setNotice(String(e)))}><Download size={15} />另存为</button>}
      </div>
      {notice && <div role="alert" className="bg-amber-500/10 p-2 text-center text-xs text-amber-400">{notice}</div>}
      <div className="flex min-h-0 flex-1">
        {rendered && outline.length > 1 && (
          <aside className="hidden w-[220px] shrink-0 overflow-auto border-r border-zinc-800 px-3 py-5 md:block">
            <div className="mb-3 px-2 text-xs font-semibold text-zinc-500">文档目录</div>
            {outline.map((h, i) => (
              <button key={i} className="block w-full rounded px-2 py-1.5 text-left text-xs leading-5 text-zinc-400 hover:bg-zinc-900 hover:text-sky-300"
                style={{ paddingLeft: 8 + (h.depth - 1) * 10 }} onClick={() => headings()[i]?.scrollIntoView({ block: "start" })}>
                {h.label}
              </button>
            ))}
          </aside>
        )}
        <div ref={scroller} className="min-w-0 flex-1 overflow-auto">
          {rendered ? (
            <article className="mc-reader mx-auto max-w-[880px] px-8 pt-6 pb-20 lg:px-14">
              <MarkdownView content={doc.content ?? ""} cloudRunId={target.runId} workspaceId={target.workspaceId} onAnchor={anchor}
                onNavigate={file => navigate(relativeFile(target.path, file))} />
            </article>
          ) : doc.kind === "image" ? (
            <img alt={doc.name} src={doc.content ?? ""} className="mx-auto max-h-full max-w-full object-contain" />
          ) : doc.kind === "pdf" ? <Pdf data={doc.content!} />
          : doc.kind === "binary" ? (
            <div className="grid h-full place-content-center justify-items-center gap-3 text-sm text-zinc-400">
              <File size={36} /><strong>{doc.name}</strong>
              <p>文件已就绪。此格式或大小暂不支持预览，可定位文件或另存为。</p>
            </div>
          ) : <Source text={doc.content ?? ""} line={target.line} column={target.column} />}
        </div>
      </div>
    </>
  );
}

export function DocumentViewer() {
  const [target, setTarget] = useState<ViewerTarget | null>(null);
  const [page, setPage] = useState<Page | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const modal = useRef<HTMLDialogElement>(null);
  const history = useRef<Page[]>([]);
  const serial = useRef(0);

  function close() {
    serial.current++;
    modal.current?.close();
    setTarget(null);
    setPage(null);
    history.current = [];
  }
  function back() {
    const previous = history.current.pop();
    if (!previous) return close();
    serial.current++;
    setBusy(false);
    setError("");
    setPage(previous);
    setTarget(previous.target);
  }
  async function load(next: ViewerTarget | null, action: Action = "download") {
    const id = ++serial.current;
    setTarget(next);
    setPage(null);
    setBusy(true);
    setError("");
    if (!modal.current?.open) modal.current?.showModal();
    try {
      const doc = await workbenchApi.readDocument(next, action);
      if (id !== serial.current) return;
      if (!doc) {
        if (!next) close();
        return;
      }
      const location = next ?? { path: doc.path };
      setTarget(location);
      setPage({ target: location, doc, scroll: 0, raw: Boolean(location.line) });
    } catch (e) {
      if (id === serial.current) setError(String(e));
    } finally {
      if (id === serial.current) setBusy(false);
    }
  }
  useEffect(() => {
    const open = (e: Event) => {
      history.current = [];
      void load((e as CustomEvent<ViewerTarget | null>).detail);
    };
    const keys = (e: KeyboardEvent) => {
      if (!modal.current?.open) return;
      if (e.key === "Escape") {
        e.preventDefault();
        close();
      }
      if (e.key === "Escape" || e.key.toLowerCase() === "c") e.stopPropagation();
    };
    window.addEventListener("megacook:document", open);
    window.addEventListener("keydown", keys, true);
    return () => {
      window.removeEventListener("megacook:document", open);
      window.removeEventListener("keydown", keys, true);
    };
  }, []);

  const cloud = Boolean(target?.runId);
  const name = page?.doc.name || target?.path.split("?")[0].split(/[\\/]/).pop() || "Markdown 阅读器";
  return (
    <dialog ref={modal} onCancel={close} aria-label="文件阅读器"
      className="m-auto h-[89vh] w-[92vw] max-w-[1320px] overflow-hidden rounded-2xl border border-zinc-700 bg-zinc-950 text-zinc-100 shadow-2xl backdrop:bg-black/60 backdrop:backdrop-blur-sm">
      <div className="flex h-full flex-col">
        <div className="flex items-center gap-3 border-b border-zinc-800 px-5 py-3">
          {history.current.length > 0 && <button className={tool} onClick={back} title="返回"><ArrowLeft size={18} /></button>}
          {cloud ? <CloudDownload className="shrink-0 text-sky-400" size={21} /> : <BookOpen className="shrink-0 text-sky-400" size={20} />}
          <div className="min-w-0 flex-1">
            <h2 className="truncate text-sm font-semibold">{name}</h2>
            <p className="truncate text-[11px] text-zinc-500" title={page?.doc.path}>
              {page?.doc.path ?? target?.path.split("?")[0]}
            </p>
          </div>
          <button className={tool} onClick={close} title="关闭 (Esc)" aria-label="关闭阅读器"><X size={18} /></button>
        </div>
        {page ? <Reader key={page.doc.path} page={page} navigate={file => {
          if (history.current.length >= 12) history.current.shift();
          history.current.push(page);
          void load({ ...file, runId: page.target.runId, workspaceId: page.target.workspaceId });
        }} /> : (
          <div className="grid flex-1 place-content-center justify-items-center gap-4 px-8 text-center text-sm">
            {busy ? <><Loader2 className="animate-spin text-sky-400" /><p>{cloud ? "正在获取云端文件…" : "正在读取文件…"}</p></> : <>
              <p className="max-w-xl whitespace-pre-wrap text-zinc-300">{error || "此链接仅包含云端路径，尚无可直接下载的文件。"}</p>
              {cloud && target && <>
                {!target.path.startsWith("https:") && !/\.(zip|rar|7z|bundle|pdf|mp4|mov|wav|exe|pak|uasset|umap)$/i.test(target.path) &&
                  <button className={tool + " bg-sky-500/20 text-sky-300"} onClick={() => void load(target, "export")}><CloudDownload size={16} />从原会话读取并打开（≤ 64 KiB，消耗额度）</button>}
                <div className="flex gap-3">
                  <button className={tool} onClick={() => void load(target, "thread")}><ExternalLink size={15} />打开原会话</button>
                  {!target.path.startsWith("https:") && <button className={tool} onClick={() => void load(target, "import")}><FolderOpen size={15} />导入已下载文件</button>}
                </div>
              </>}
            </>}
          </div>
        )}
      </div>
    </dialog>
  );
}
