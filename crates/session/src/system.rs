//! Small integrations with the desktop: file manager, browser, notifications, the `perusal://` link handler, exports.
use crate::{data_dir, themes_dir, Error, Result};
use std::path::{Path, PathBuf};

fn detached(prog: &str, args: &[&std::ffi::OsStr]) -> Result<()> {
    std::process::Command::new(prog)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| Error::NotFound(format!("cannot start {prog}: {e}")))
}

/// Opens a folder in the platform file manager, creating it first.
pub fn open_dir(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path).map_err(|e| Error::Internal(e.to_string()))?;
    let prog = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    detached(prog, &[path.as_os_str()])
}

/// Opens a web link in the default browser. Only http(s) links are accepted.
pub fn open_url(url: &str) -> Result<()> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err(Error::InvalidInput("only web links can be opened".into()));
    }
    let prog = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    detached(prog, &[std::ffi::OsStr::new(url)])
}

/// Writes the AGENTS.md that explains the theme format to an AI agent, if the folder does not have one yet.
pub fn ensure_theme_docs() -> PathBuf {
    let d = themes_dir();
    let _ = std::fs::create_dir_all(&d);
    let f = d.join("AGENTS.md");
    if !f.exists() {
        let _ = std::fs::write(&f, crate::themes::DOCS);
    }
    d
}

/// Saves a Markdown export of a local review and returns its path.
pub fn export_markdown_file(title: &str, md: &str) -> Result<PathBuf> {
    let d = data_dir().join("exports");
    std::fs::create_dir_all(&d).map_err(|e| Error::Internal(e.to_string()))?;
    let safe: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let f = d.join(format!("{safe}-{stamp}.md"));
    std::fs::write(&f, md).map_err(|e| Error::Internal(e.to_string()))?;
    Ok(f)
}

/// Registers this binary (the AppImage when running from one) as the `perusal://` handler for the current user.
pub fn register_link_handler() -> Result<PathBuf> {
    let exe = perusal_app::desktop::appimage()
        .or_else(|| std::env::current_exe().ok())
        .ok_or_else(|| Error::Internal("cannot tell which program is running".into()))?;
    register_link_handler_for(&exe)
}

/// Where [`register_link_handler_for`] writes its desktop entry.
pub fn link_handler_path() -> Result<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| Error::Internal("HOME is not set".into()))?;
    Ok(perusal_app::desktop::entry_path(
        &home,
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .as_deref(),
    ))
}

/// Makes the program at `exe` the `perusal://` handler for the current user (Linux desktops).
pub fn register_link_handler_for(exe: &std::path::Path) -> Result<PathBuf> {
    let path = link_handler_path()?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| Error::Internal(e.to_string()))?;
    std::fs::write(&path, perusal_app::desktop::entry(exe, None))
        .map_err(|e| Error::Internal(e.to_string()))?;
    // best effort: refresh the desktop database and make it the default scheme handler
    let _ = std::process::Command::new("update-desktop-database")
        .arg(path.parent().unwrap())
        .output();
    let _ = std::process::Command::new("xdg-mime")
        .args(["default", "perusal.desktop", "x-scheme-handler/perusal"])
        .output();
    Ok(path)
}

/// Best-effort desktop notification (notify-send on Linux, osascript on macOS). Never blocks or fails the caller.
pub fn desktop_notify(title: &str, body: &str) {
    let (t, b) = (title.to_string(), body.to_string());
    std::thread::spawn(move || {
        let _ = send_notification(&t, &b);
    });
}

/// Sends one desktop notification and waits, so a short-lived process can say whether it worked.
pub fn send_notification(title: &str, body: &str) -> Result<()> {
    if cfg!(target_os = "windows") {
        return Err(Error::NotFound(
            "desktop notifications are not supported on this platform".into(),
        ));
    }
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("osascript");
        c.args([
            "-e",
            &format!(
                "display notification {:?} with title {:?}",
                body,
                format!("Perusal: {title}")
            ),
        ]);
        c
    } else {
        let mut c = std::process::Command::new("notify-send");
        c.args(["--app-name=Perusal", &format!("Perusal: {title}"), body]);
        c
    };
    let prog = cmd.get_program().to_string_lossy().into_owned();
    let out = cmd
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| Error::NotFound(format!("cannot start {prog}: {e}")))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(Error::Internal(format!(
            "{prog} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )))
    }
}
