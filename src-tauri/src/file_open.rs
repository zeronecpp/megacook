use std::path::{Component, Path, PathBuf};

pub(crate) fn resolve(root: &Path, path: &str) -> Result<PathBuf, String> {
    let input = Path::new(path);
    if path.is_empty() || path.chars().any(char::is_control)
        || input.components().any(|part| match part {
            Component::ParentDir => true,
            Component::Normal(name) => name.to_string_lossy().contains(':'),
            #[cfg(windows)]
            Component::Prefix(p) => !matches!(p.kind(), std::path::Prefix::Disk(_)),
            _ => false,
        })
    {
        return Err(format!("无效的项目路径: {path}"));
    }
    #[cfg(windows)]
    if input.has_root() && !input.is_absolute() {
        return Err(format!("本机无法直接打开远端路径，请先同步到项目目录: {path}"));
    }
    if !input.is_absolute() && input.components().any(|c| matches!(c, Component::Prefix(_))) {
        return Err(format!("请使用完整路径: {path}"));
    }
    let root = root.canonicalize().map_err(|e| format!("项目目录不可用: {e}"))?;
    let file = root.join(input).canonicalize()
        .map_err(|e| format!("无法访问 {path}。请确认文件已保存到本地项目目录。\n{e}"))?;
    if !file.starts_with(&root) || !(file.is_file() || file.is_dir()) {
        return Err(format!("只能打开当前项目内的文件或文件夹: {path}"));
    }
    // Windows canonicalization returns a verbatim path that desktop apps may not accept.
    #[cfg(windows)]
    if let Some(local) = file.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        if !local.starts_with("UNC\\") {
            return Ok(PathBuf::from(local));
        }
    }
    Ok(file)
}

#[cfg(windows)]
pub(crate) fn open_document(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: the path is NUL-terminated, lives through the call, and has no shell arguments.
    let status = unsafe {
        ShellExecuteW(null_mut(), windows_sys::w!("open"), wide.as_ptr(), null(), null(), SW_SHOWNORMAL)
    } as isize;
    if status <= 32 {
        return Err(format!("无法使用系统默认应用打开 {}（错误 {status}）", path.display()));
    }
    Ok(())
}

#[cfg(windows)]
fn open_source(path: &Path, line: Option<u32>, column: Option<u32>) -> Result<(), String> {
    use std::process::Command;
    for base in ["LOCALAPPDATA", "ProgramFiles"].iter().filter_map(std::env::var_os) {
        for exe in [r"Programs\Microsoft VS Code\Code.exe", r"Microsoft VS Code\Code.exe",
                    r"Programs\cursor\Cursor.exe", r"Cursor\Cursor.exe"] {
            let editor = PathBuf::from(&base).join(exe);
            if !editor.is_file() {
                continue;
            }
            let mut cmd = Command::new(editor);
            if let Some(n) = line {
                cmd.arg("--goto").arg(format!("{}:{n}:{}", path.display(), column.unwrap_or(1)));
            } else {
                cmd.arg(path);
            }
            if cmd.spawn().is_ok() {
                return Ok(());
            }
        }
    }
    let windows = std::env::var_os("SystemRoot").ok_or("找不到 Windows 目录")?;
    Command::new(PathBuf::from(windows).join(r"System32\notepad.exe"))
        .arg(path).spawn().map(|_| ()).map_err(|e| format!("无法启动文本编辑器: {e}"))
}

#[cfg(windows)]
pub fn open(root: &Path, path: &str, line: Option<u32>, column: Option<u32>) -> Result<(), String> {
    let file = resolve(root, path)?;
    if file.is_dir() {
        return open_document(&file);
    }
    // Only pass known document formats to file associations. Never run a linked script.
    let ext = file.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    match ext.as_str() {
        "pdf" | "docx" | "xlsx" | "pptx" | "csv" | "zip" | "7z" | "rar" | "html" | "htm"
        | "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "mp4" | "mov" | "wav" | "mp3" => open_document(&file),
        "exe" | "dll" | "lnk" | "msi" | "com" | "scr" | "url" | "uasset" | "umap" | "pak" | "bin" => {
            crate::workspace::silent_command("explorer.exe").arg(format!("/select,{}", file.display()))
                .spawn().map(|_| ()).map_err(|e| format!("无法定位文件: {e}"))
        }
        _ => open_source(&file, line, column),
    }
}

#[cfg(not(windows))]
pub fn open(root: &Path, path: &str, _line: Option<u32>, _column: Option<u32>) -> Result<(), String> {
    let file = resolve(root, path)?;
    let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    std::process::Command::new(program).arg(file).spawn().map(|_| ()).map_err(|e| format!("无法打开文件: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_project_links_only() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let file = root.join("lib.rs");
        assert_eq!(resolve(&root, "./lib.rs").unwrap(), file);
        assert_eq!(resolve(&root, file.to_str().unwrap()).unwrap(), file);
        assert!(resolve(&root, "../Cargo.toml").is_err());
        assert!(resolve(&root, root.parent().unwrap().join("Cargo.toml").to_str().unwrap()).is_err());
        assert!(resolve(&root, "missing-file.rs").is_err());
        assert!(resolve(&root, "lib.rs:stream").is_err());
        #[cfg(windows)]
        for path in [r"\\server\share\file", r"\\?\C:\Windows", "D:lib.rs", "/workspace/remote"] {
            assert!(resolve(&root, path).is_err());
        }
    }
}
