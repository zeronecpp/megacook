use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};
use crate::document::{preview, temp_root, Preview};
use tauri_plugin_dialog::DialogExt;

fn valid_session(id: &str) -> bool {
    id.len() == 36 && id.bytes().enumerate().all(|(i, ch)| {
        if matches!(i, 8 | 13 | 18 | 23) { ch == b'-' } else { ch.is_ascii_hexdigit() }
    })
}

// Never join a cloud URI to the active game checkout. Paths are relative to a
// single session, including shared/downloads and links written as ./repo/...
fn relative_path(raw: &str) -> Result<PathBuf, String> {
    let path = raw.strip_prefix("/workspace/")
        .or_else(|| raw.strip_prefix("/mnt/data/").map(|_| &raw[1..]))
        .unwrap_or(raw);
    let path = path.strip_prefix("./").unwrap_or(path);
    for part in path.split('/') {
        let base = part.split('.').next().unwrap_or_default().to_ascii_uppercase();
        if part.is_empty() || part.ends_with(['.', ' '])
            || part.chars().any(|c| c.is_control() || r#"\:*?"<>|"#.contains(c))
            || matches!(base.as_str(), "AUX" | "PRN" | "CON" | "NUL")
            || (base.len() == 4 && (base.starts_with("COM") || base.starts_with("LPT"))
                && base.as_bytes()[3].is_ascii_digit())
        {
            return Err("无效的云端文件路径".into());
        }
    }
    Ok(PathBuf::from(path))
}

// Publish only complete files. Concurrent requests must never see a partial download.
fn save_copy(root: &Path, rel: &Path, mut input: impl std::io::Read) -> Result<(), String> {
    let target = root.join(rel);
    let parent = target.parent().ok_or("无法确定下载目录")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let canonical = parent.canonicalize().map_err(|e| e.to_string())?;
    if !canonical.starts_with(root.canonicalize().map_err(|e| e.to_string())?) {
        return Err("无效的下载目录".into());
    }
    let staging = parent.join(format!(".{}.part", uuid::Uuid::new_v4()));
    let mut output = std::fs::File::create_new(&staging).map_err(|e| e.to_string())?;
    let result = std::io::copy(&mut input, &mut output);
    drop(output);
    let result = result.and_then(|_| std::fs::rename(&staging, &target));
    if let Err(e) = result {
        let _ = std::fs::remove_file(&staging);
        if !target.is_file() { return Err(e.to_string()); }
    }
    Ok(())
}

fn direct_url(path: &str) -> Result<tauri::Url, String> {
    let url = tauri::Url::parse(path).map_err(|_| "下载地址无效")?;
    let host = url.host_str().unwrap_or_default();
    if url.scheme() != "https" || url.port().is_some() || !url.username().is_empty()
        || url.password().is_some() || !(host.ends_with(".oaiusercontent.com")
            || host == "raw.githubusercontent.com") {
        return Err("不支持此下载地址".into());
    }
    Ok(url)
}

fn download(url: &tauri::Url, target: &Path) -> Result<(), String> {
    use std::io::Write;
    use std::process::Stdio;
    let parent = target.parent().ok_or("无效路径")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let part = parent.join(format!("{}.part", uuid::Uuid::new_v4()));
    #[cfg(windows)]
    let curl = PathBuf::from(std::env::var_os("SystemRoot").ok_or("找不到 Windows 目录")?)
        .join(r"System32\curl.exe");
    #[cfg(not(windows))]
    let curl = PathBuf::from("curl");
    // Keep signed URLs out of command lines and logs. No redirects to other origins.
    let mut child = crate::workspace::silent_command(&curl.to_string_lossy())
        .args(["-q", "--silent", "--fail", "--globoff", "--proto", "=https",
               "--max-time", "90", "--max-filesize", "268435456", "--output"])
        .arg(&part).args(["--write-out", "%{response_code}", "--config", "-"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().map_err(|e| format!("无法启动下载: {e}"))?;
    let encoded = url.as_str().replace('\\', "\\\\").replace('"', "\\\"");
    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "url = \"{encoded}\"");
    }
    let result = child.wait_with_output().map_err(|e| e.to_string()).and_then(|out| {
        if !out.status.success() || out.stdout != b"200" {
            return Err("下载失败，地址可能已过期或需要登录".to_string());
        }
        std::fs::rename(&part, target).map_err(|e| e.to_string())
    });
    if result.is_err() { let _ = std::fs::remove_file(&part); }
    result
}

fn from_cache(root: &Path, legacy: &Path, rel: &Path) -> Result<Option<Preview>, String> {
    let name = rel.to_str().ok_or("无效文件名")?;
    if root.join(rel).is_file() {
        return preview(&crate::file_open::resolve(root, name)?, "temp").map(Some);
    }
    if legacy.join(rel).is_file() {
        let source = crate::file_open::resolve(legacy, name)?;
        save_copy(root, rel, std::fs::File::open(source).map_err(|e| e.to_string())?)?;
        return preview(&root.join(rel), "cached").map(Some);
    }
    Ok(None)
}

pub fn handle(
    app: &AppHandle,
    session: &str,
    action: &str,
    path: &str,
) -> Result<Option<Preview>, String> {
    if !valid_session(session) {
        return Err("无效的 Codex Cloud 会话 ID".into());
    }
    if action == "thread" {
        let uri = format!("codex://threads/{session}");
        #[cfg(windows)]
        crate::file_open::open_document(Path::new(&uri))
            .map_err(|_| format!("无法启动 Codex，请在 Codex 中打开会话 {session}"))?;
        #[cfg(not(windows))]
        std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" })
            .arg(uri).spawn().map_err(|e| e.to_string())?;
        return Ok(None);
    }

    let root = temp_root().join(session);
    if path.starts_with("https://") {
        use sha2::{Sha256, Digest};
        let url = direct_url(path)?;
        let key: String = Sha256::digest(path.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        let name = url.path_segments().and_then(|mut parts| parts.next_back())
            .filter(|n| !n.is_empty()).unwrap_or("download");
        let dest = root.join("https").join(key).join(relative_path(name)?);
        if !dest.is_file() { download(&url, &dest)?; }
        return preview(&dest, "download").map(Some);
    }
    let legacy = app.path().app_config_dir().map_err(|e| e.to_string())?
        .join("cloud-files").join(session);
    let rel = relative_path(path)?;
    if let Some(doc) = from_cache(&root, &legacy, &rel)? { return Ok(Some(doc)); }
    match action {
        "download" => return Ok(None),
        "import" => {
            let name = rel.file_name().ok_or("缺少文件名")?.to_string_lossy();
            let Some(selected) = app.dialog().file()
                .set_title(format!("选择已下载的 {name}"))
                .set_file_name(name.to_string())
                .blocking_pick_file() else { return Ok(None) };
            let source = selected.into_path().map_err(|e| e.to_string())?;
            if !source.is_file() || source.file_name() != rel.file_name() {
                return Err("请选择与云端链接同名的已下载文件".into());
            }
            save_copy(&root, &rel, std::fs::File::open(source).map_err(|e| e.to_string())?)?;
        }
        "export" => {
            let confirmed = app.dialog().message(format!(
                "将向原 Codex Cloud 会话发送一次只读导出请求，会消耗额度并将文件内容写入云会话记录。请勿导出敏感文件。\n\n{path}\n\n仅支持不超过 64 KiB 的文件。确认继续？"
            )).title("确认云端导出")
                .buttons(tauri_plugin_dialog::MessageDialogButtons::OkCancel)
                .blocking_show();
            if !confirmed { return Ok(None); }
            let bytes = crate::cloud_export::read(session, path)?;
            save_copy(&root, &rel, bytes.as_slice())?;
        }
        _ => return Err("不支持的云文件操作".into()),
    }
    preview(&root.join(rel), if action == "import" { "import" } else { "download" }).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "explicit network check against a public Markdown file"]
    fn download_markdown_over_https() {
        let url = direct_url("https://raw.githubusercontent.com/rust-lang/rust/master/README.md").unwrap();
        let dest = temp_root().join("download-check/README.md");
        download(&url, &dest).unwrap();
        let doc = preview(&dest, "download").unwrap();
        assert_eq!(doc.kind, "markdown");
        assert!(doc.content.unwrap().contains("Rust"));
        eprintln!("{} bytes downloaded to {}", doc.size, doc.path);
        std::fs::remove_file(dest).unwrap();
    }

    #[test]
    fn temp_download_is_scoped_and_complete() {
        let legacy = temp_root().join("old");
        let root = temp_root().join("session");
        let rel = relative_path("/workspace/game/docs/测试.md").unwrap();
        assert!(from_cache(&root, &legacy, &rel).unwrap().is_none());
        save_copy(&legacy, &rel, "# 文档".as_bytes()).unwrap();
        let result = from_cache(&root, &legacy, &rel).unwrap().unwrap();
        assert_eq!(result.content.as_deref(), Some("# 文档"));
        assert!(Path::new(&result.path).starts_with(&root));
        assert_eq!(from_cache(&root, &legacy, &rel).unwrap().unwrap().source, "temp");
        assert!(direct_url("https://files.oaiusercontent.com/a.md").is_ok());
        assert!(direct_url("https://files.oaiusercontent.com.example.org/a.md").is_err());
        assert!(direct_url("https://raw.githubusercontent.com@localhost/x").is_err());
        std::fs::remove_file(root.join(&rel)).unwrap();
        std::fs::remove_file(legacy.join(&rel)).unwrap();
    }

    #[test]
    fn maps_only_project_and_download_links() {
        assert_eq!(relative_path("/workspace/Repo/docs/a.md"), relative_path("./Repo/docs/a.md"));
        assert_eq!(relative_path("docs/a.md").unwrap(), Path::new("docs/a.md"));
        assert_eq!(relative_path("/workspace/shared/downloads/测试 1.zip").unwrap(),
            Path::new("shared/downloads/测试 1.zip"));
        for path in ["", "../a", "/etc/passwd", "/workspace/../a", "a/.. /b", "a/CON.txt",
            "C:/temp/test", "//share/a", r"a\..\b", "a:b", "LPT2.txt"] {
            assert!(relative_path(path).is_err(), "{path}");
        }
        assert!(valid_session("01234567-89ab-cdef-0123-456789abcdef"));
        assert!(!valid_session("../../other"));
    }
}
