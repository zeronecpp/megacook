use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

const MAX_TEXT: u64 = 4 * 1024 * 1024;
const MAX_MEDIA: u64 = 24 * 1024 * 1024;

// A fresh directory for each client instance prevents old files shadowing new downloads.
pub fn temp_root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| std::env::temp_dir().join(format!("MegaCook-{}", uuid::Uuid::new_v4())))
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub kind: &'static str,
    pub source: &'static str,
    pub content: Option<String>,
}

pub fn preview(file: &Path, source: &'static str) -> Result<Preview, String> {
    let mut input = std::fs::File::open(file).map_err(|e| e.to_string())?;
    let meta = input.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() { return Err("请选择文件".into()); }
    let mut result = Preview {
        path: file.to_string_lossy().into_owned(),
        name: file.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        size: meta.len(),
        kind: "binary",
        source,
        content: None,
    };
    let ext = file.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let mime = match ext.as_str() {
        "pdf" => Some("application/pdf"),
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "zip" | "bundle" | "rar" | "7z" | "exe" | "dll" | "uasset" | "umap" => return Ok(result),
        _ => None,
    };
    let limit = if mime.is_some() { MAX_MEDIA } else { MAX_TEXT };
    if meta.len() > limit { return Ok(result); }
    let mut bytes = Vec::new();
    input.by_ref().take(limit + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit { return Ok(result); }
    if let Some(mime) = mime {
        result.kind = if ext == "pdf" { "pdf" } else { "image" };
        result.content = Some(format!("data:{mime};base64,{}", crate::ade::base64_encode(&bytes)));
    } else if !bytes.contains(&0) {
        result.kind = match ext.as_str() {
            "md" | "markdown" | "mdown" | "mkd" => "markdown",
            _ => "text",
        };
        result.content = Some(crate::workspace::decode_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes)));
    }
    Ok(result)
}

pub fn handle(app: &AppHandle, project: &Path, path: Option<&str>, action: &str)
    -> Result<Option<Preview>, String>
{
    if action == "pick" {
        let Some(pick) = app.dialog().file().set_title("打开 Markdown 文档")
            .add_filter("Markdown", &["md","markdown","mdown","mkd"])
            .blocking_pick_file() else { return Ok(None); };
        let file = pick.into_path().map_err(|e| e.to_string())?;
        return preview(&file, "picked").map(Some);
    }
    let path = path.ok_or("缺少文档路径")?;
    let temporary = Path::new(path).starts_with(temp_root());
    let file = crate::file_open::resolve(if temporary { temp_root() } else { project }, path)?;
    match action {
        "preview" => preview(&file, if temporary { "temp" } else { "local" }).map(Some),
        "save" => {
            let name = file.file_name().ok_or("无效文件名")?.to_string_lossy();
            if let Some(dest) = app.dialog().file().set_file_name(name.to_string()).blocking_save_file() {
                let dest = dest.into_path().map_err(|e| e.to_string())?;
                if dest.canonicalize().ok() != file.canonicalize().ok() {
                    std::fs::copy(&file, dest).map_err(|e| format!("另存为失败: {e}"))?;
                }
            }
            Ok(None)
        }
        _ => Err("不支持的文件操作".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_bom_markdown_and_never_renders_html_as_a_page() {
        let root = temp_root().join("preview-test");
        std::fs::create_dir_all(&root).unwrap();
        let md = root.join("中文.MD");
        std::fs::write(&md, "\u{feff}# 标题\n\n正文").unwrap();
        let doc = preview(&md, "temp").unwrap();
        assert_eq!(doc.kind, "markdown");
        assert_eq!(doc.content.unwrap(), "# 标题\n\n正文");
        let html = root.join("code.html");
        std::fs::write(&html, "<script>alert()</script>").unwrap();
        assert_eq!(preview(&html, "temp").unwrap().kind, "text");
        std::fs::remove_file(md).unwrap();
        std::fs::remove_file(html).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
