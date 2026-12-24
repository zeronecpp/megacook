export interface FileReference {
  path: string;
  line?: number;
  column?: number;
}

export function downloadLink(value: string): boolean {
  try {
    const url = new URL(value);
    return url.protocol === "https:" && !url.port && !url.username && !url.password &&
      (url.hostname.endsWith(".oaiusercontent.com") || url.hostname === "raw.githubusercontent.com");
  } catch {
    return false;
  }
}

export function relativeFile(base: string, file: FileReference): FileReference {
  const path = file.path.replace(/\\/g, "/");
  if (downloadLink(base) && !drive.test(path)) {
    const url = new URL(path, base);
    if (downloadLink(url.href)) return { ...file, path: url.href };
  }
  if (drive.test(path) || path.startsWith("/") || downloadLink(path)) return file;
  const parts = base.replace(/\\/g, "/").split("/");
  parts.pop();
  for (const part of path.split("/")) {
    if (part === "." || !part) continue;
    if (part === "..") {
      if (parts.length === 0 || !parts.at(-1) || parts.at(-1)?.endsWith(":")) return file;
      parts.pop();
    } else parts.push(part);
  }
  return { ...file, path: parts.join("/") };
}

const drive = /^\/?[a-z]:[\\/]/i;
const location = /(?:#L(\d+)(?:C(\d+))?(?:-L?\d+(?:C\d+)?)?|:(\d+)(?::(\d+))?)$/i;

// Markdown destinations are URI-encoded. Inline code and Git paths are literal.
export function fileReference(value: string, inline = false): FileReference | null {
  let path = value.trim().replace(/^sandbox:(?=\/(?:workspace|mnt\/data)\/)/i, "");
  if (!path || /^[#?]/.test(path) || /^[/\\]{2}/.test(path)) return null;
  if (/^file:\/\//i.test(path)) {
    path = path.slice(7);
    if (!path.startsWith("/") && !drive.test(path)) return null;
  }

  const pos = location.exec(path);
  if (pos) path = path.slice(0, pos.index);
  if (!inline) {
    path = path.split(/[?#]/, 1)[0];
    try {
      path = decodeURIComponent(path);
    } catch {
      // Keep literal percent signs in filenames.
    }
  }
  if (drive.test(path) && path.startsWith("/")) path = path.slice(1);
  if (!path || /^[/\\]{2}/.test(path) || /[\x00-\x1f<>"|?*]/.test(path) || path.replace(drive, "").includes(":")) {
    return null;
  }
  if (inline) {
    const filename = /\.(?:[ch](?:pp|xx)?|cs|py|tsx?|jsx?|rs|go|java|sh|ps1|bat|md|txt|log|json|ini|xml|ya?ml|csv|html?|css|pdf|zip|png|jpe?g|xlsx?|docx?|pptx?|uasset|uproject)$/i;
    const hasDirectory = /[\\/]/.test(path);
    if (!(hasDirectory ? /\.[a-z0-9_+-]{1,16}$/i.test(path) : filename.test(path))) return null;
    if (/^(?:[-/]\w+\s|.*\s[=+]\s|(?:git|node|python|npm|cargo|cat|cd)\s)/i.test(path)) return null;
  }
  const line = Number(pos?.[1] ?? pos?.[3]) || undefined;
  const column = Number(pos?.[2] ?? pos?.[4]) || undefined;
  return { path, line, column };
}
