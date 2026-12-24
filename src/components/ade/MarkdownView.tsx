import { createContext, useContext, useState, type ReactNode } from "react";
import ReactMarkdown, { defaultUrlTransform } from "react-markdown";
import remarkGfm from "remark-gfm";
import { Check, Copy, Download } from "lucide-react";
import { workbenchApi } from "../../api/tauri";
import { downloadLink, fileReference, type FileReference } from "./fileReference";

const InsideLink = createContext(false);
const LinkContext = createContext<Pick<MarkdownViewProps, "cloudRunId" | "onNavigate">>({});

function FileButton({ file, children, className }: {
  file: FileReference;
  children: ReactNode;
  className: string;
}) {
  const { cloudRunId, onNavigate } = useContext(LinkContext);
  const [busy, setBusy] = useState(false);
  return (
    <button
      type="button"
      title={`${cloudRunId ? "下载并预览" : "打开"} ${file.path.split("?")[0]}`}
      disabled={busy}
      onClick={async () => {
        setBusy(true);
        try {
          if (onNavigate) onNavigate(file);
          else await workbenchApi.openWorkspaceFile(file, cloudRunId);
        } finally {
          setBusy(false);
        }
      }}
      className={className}
    >
      {children}
      {cloudRunId && <Download aria-hidden="true" className="ml-1 inline h-3 w-3 align-baseline" />}
    </button>
  );
}

function InlineCode({ children }: { children: ReactNode }) {
  const inLink = useContext(InsideLink);
  const file = !inLink && fileReference(extractText(children), true);
  const code = (
    <code className="rounded bg-zinc-800/90 px-1.5 py-0.5 font-mono text-[11px] text-sky-200">
      {children}
    </code>
  );
  return file ? (
    <FileButton
      file={file}
      className="cursor-pointer text-left underline decoration-sky-500/40 underline-offset-2 hover:decoration-sky-300"
    >
      {code}
    </FileButton>
  ) : code;
}

interface MarkdownViewProps {
  content: string;
  cloudRunId?: string;
  onNavigate?: (file: FileReference) => void;
  onAnchor?: (anchor: string) => void;
  className?: string;
}

function CodeBlock({
  language,
  code,
}: {
  language: string | null;
  code: string;
}) {
  const [copied, setCopied] = useState(false);

  const handleCopy = () => {
    void navigator.clipboard.writeText(code).then(() => {
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1400);
    });
  };

  return (
    <div className="my-2.5 overflow-hidden rounded-lg border border-zinc-800 bg-[#0b0d12]">
      <div className="flex items-center justify-between border-b border-zinc-800/80 bg-zinc-900/70 px-3 py-1">
        <span className="font-mono text-[10px] uppercase tracking-wider text-zinc-500">
          {language || "text"}
        </span>
        <button
          type="button"
          onClick={handleCopy}
          className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[10px] text-zinc-400 transition hover:bg-zinc-800 hover:text-zinc-200"
        >
          {copied ? (
            <>
              <Check className="h-3 w-3 text-emerald-400" />
              <span className="text-emerald-300">已复制</span>
            </>
          ) : (
            <>
              <Copy className="h-3 w-3" />
              <span>复制</span>
            </>
          )}
        </button>
      </div>
      <pre className="mc-code-surface mc-dark-terminal overflow-x-auto p-3 font-mono text-zinc-200">
        <code>{code}</code>
      </pre>
    </div>
  );
}

function extractText(node: ReactNode): string {
  if (typeof node === "string" || typeof node === "number") {
    return String(node);
  }
  if (Array.isArray(node)) {
    return node.map(extractText).join("");
  }
  if (node && typeof node === "object" && "props" in node) {
    const props = (node as { props?: { children?: ReactNode } }).props;
    return extractText(props?.children);
  }
  return "";
}

export function MarkdownView({ content, cloudRunId, onNavigate, onAnchor, className = "" }: MarkdownViewProps) {
  return (
    <div
      className={`ade-markdown min-w-0 break-words text-[12.5px] leading-6 text-zinc-200 ${className}`}
    >
      <LinkContext.Provider value={{ cloudRunId, onNavigate }}>
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        urlTransform={(url, key, node) =>
          node.tagName === "a" && key === "href" && fileReference(url)
            ? url
            : defaultUrlTransform(url)
        }
        components={{
          h1: ({ children }) => (
            <h1 className="mt-4 mb-2 border-b border-zinc-800 pb-1.5 text-base font-semibold text-zinc-100 first:mt-0">
              {children}
            </h1>
          ),
          h2: ({ children }) => (
            <h2 className="mt-4 mb-2 border-b border-zinc-800/70 pb-1 text-sm font-semibold text-zinc-100 first:mt-0">
              {children}
            </h2>
          ),
          h3: ({ children }) => (
            <h3 className="mt-3 mb-1.5 text-[13px] font-semibold text-zinc-100 first:mt-0">
              {children}
            </h3>
          ),
          h4: ({ children }) => (
            <h4 className="mt-2.5 mb-1 text-xs font-semibold text-zinc-200 first:mt-0">
              {children}
            </h4>
          ),
          p: ({ children }) => (
            <p className="my-2 whitespace-pre-wrap first:mt-0 last:mb-0">
              {children}
            </p>
          ),
          ul: ({ children }) => (
            <ul className="my-2 list-disc space-y-1 pl-5 first:mt-0 last:mb-0">
              {children}
            </ul>
          ),
          ol: ({ children }) => (
            <ol className="my-2 list-decimal space-y-1 pl-5 first:mt-0 last:mb-0">
              {children}
            </ol>
          ),
          li: ({ children }) => (
            <li className="leading-6 text-zinc-200">{children}</li>
          ),
          blockquote: ({ children }) => (
            <blockquote className="my-2.5 border-l-2 border-sky-500/60 bg-sky-500/[0.04] py-1 pr-3 pl-3 text-zinc-300">
              {children}
            </blockquote>
          ),
          hr: () => <hr className="my-3 border-zinc-800" />,
          a: ({ href, children }) => {
            const file = href && (cloudRunId && downloadLink(href) ? { path: href } : fileReference(href));
            const label = <InsideLink.Provider value>{children}</InsideLink.Provider>;
            const style = "cursor-pointer text-left text-sky-400 underline decoration-sky-500/40 underline-offset-2 hover:text-sky-300";
            if (onAnchor && href?.startsWith("#")) {
              return <button type="button" className={style} onClick={() => onAnchor(href.slice(1))}>{label}</button>;
            }
            if (file) {
              return (
                <FileButton file={file} className={style}>{label}</FileButton>
              );
            }
            return href && defaultUrlTransform(href) ? (
              <a href={href} target="_blank" rel="noreferrer" className={style}>
                {label}
              </a>
            ) : label;
          },
          img: ({ src, alt }) => {
            if (!src || !onNavigate) return <img src={src} alt={alt} />;
            const file = fileReference(src);
            return file ? (
              <FileButton file={file} className="text-left text-sky-400 underline">
                {alt || file.path}
              </FileButton>
            ) : <span>{alt || "外部图片"}</span>;
          },
          strong: ({ children }) => (
            <strong className="font-semibold text-zinc-100">{children}</strong>
          ),
          table: ({ children }) => (
            <div className="my-2.5 overflow-x-auto rounded-lg border border-zinc-800">
              <table className="w-full border-collapse text-left text-xs">
                {children}
              </table>
            </div>
          ),
          thead: ({ children }) => (
            <thead className="bg-zinc-900/90 text-[11px] font-semibold text-zinc-200">
              {children}
            </thead>
          ),
          tbody: ({ children }) => (
            <tbody className="divide-y divide-zinc-800/80 bg-zinc-950/60">
              {children}
            </tbody>
          ),
          th: ({ children }) => (
            <th className="border-r border-zinc-800/70 px-2.5 py-1.5 last:border-r-0">
              {children}
            </th>
          ),
          td: ({ children }) => (
            <td className="border-r border-zinc-800/60 px-2.5 py-1.5 align-top text-zinc-300 last:border-r-0">
              {children}
            </td>
          ),
          pre: ({ children }) => {
            const child = Array.isArray(children) ? children[0] : children;
            const childProps =
              child && typeof child === "object" && "props" in child
                ? (child as { props?: { className?: string; children?: ReactNode } })
                    .props
                : undefined;
            const classNameStr = childProps?.className ?? "";
            const langMatch = /language-([^\s]+)/.exec(classNameStr);
            const rawCode = extractText(childProps?.children ?? children).replace(
              /\n$/,
              "",
            );
            return (
              <CodeBlock
                language={langMatch ? langMatch[1] : null}
                code={rawCode}
              />
            );
          },
          code: ({ className: codeClass, children }) => {
            if (codeClass?.includes("language-")) {
              return <code className={codeClass}>{children}</code>;
            }
            return <InlineCode>{children}</InlineCode>;
          },
        }}
      >
        {content}
      </ReactMarkdown>
      </LinkContext.Provider>
    </div>
  );
}
