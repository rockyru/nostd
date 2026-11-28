use std::env;
use std::path::PathBuf;
use std::process::Command;
#[cfg(windows)]
use std::process::Stdio;

use crate::error::AppError;

const ALLOWED_SSH_TOOLS: &[&str] = &["ssh", "sftp", "ssh-keyscan", "ssh-keygen"];

/// Returns the current user's home directory across Unix (`HOME`) and Windows
/// (`USERPROFILE`, or `HOMEDRIVE` + `HOMEPATH`).
pub fn user_home_dir() -> Option<PathBuf> {
    if let Some(home) = env::var_os("HOME").filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(home));
    }
    #[cfg(windows)]
    {
        if let Some(profile) = env::var_os("USERPROFILE").filter(|s| !s.is_empty()) {
            return Some(PathBuf::from(profile));
        }
        if let (Some(drive), Some(path)) = (env::var_os("HOMEDRIVE"), env::var_os("HOMEPATH")) {
            let combined = format!("{}{}", drive.to_string_lossy(), path.to_string_lossy());
            if !combined.is_empty() {
                return Some(PathBuf::from(combined));
            }
        }
    }
    None
}

#[cfg(windows)]
fn windows_binary_candidates(dir: &std::path::Path, name: &str) -> Vec<PathBuf> {
    if name.to_ascii_lowercase().ends_with(".exe") || name.to_ascii_lowercase().ends_with(".cmd") {
        return vec![dir.join(name)];
    }
    vec![
        dir.join(format!("{name}.exe")),
        dir.join(format!("{name}.cmd")),
        dir.join(name),
    ]
}

/// Resolves an allowlisted executable from explicit per-OS locations without
/// shell interpolation.
pub fn resolve_allowlisted_binary(
    name: &str,
    unix_paths: &[&str],
    windows_paths: &[&str],
    include_user_local: bool,
) -> Option<PathBuf> {
    if name.trim().is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.contains("..")
    {
        return None;
    }

    #[cfg(unix)]
    {
        let _ = windows_paths;
        if include_user_local {
            if let Some(home) = user_home_dir() {
                let candidate = home.join(".local").join("bin").join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        for raw in unix_paths {
            let p = PathBuf::from(raw);
            if p.is_file() {
                return Some(p);
            }
        }
        None
    }

    #[cfg(windows)]
    {
        let _ = unix_paths;
        for raw in windows_paths {
            let p = PathBuf::from(raw);
            if p.is_file() {
                return Some(p);
            }
        }
        let mut dirs: Vec<PathBuf> = Vec::new();
        if include_user_local {
            if let Some(home) = user_home_dir() {
                dirs.push(home.join(".local").join("bin"));
            }
        }
        if let Some(local_app_data) = env::var_os("LOCALAPPDATA").filter(|s| !s.is_empty()) {
            let base = PathBuf::from(local_app_data);
            dirs.push(base.join("Programs").join(name));
            dirs.push(base.join("Microsoft").join("WinGet").join("Links"));
        }
        if let Some(app_data) = env::var_os("APPDATA").filter(|s| !s.is_empty()) {
            dirs.push(PathBuf::from(app_data).join("npm"));
        }
        if let Some(program_files) = env::var_os("ProgramFiles").filter(|s| !s.is_empty()) {
            dirs.push(PathBuf::from(program_files).join(name));
        }
        for dir in dirs {
            for candidate in windows_binary_candidates(&dir, name) {
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = (unix_paths, windows_paths, include_user_local);
        None
    }
}

pub fn resolve_git_binary() -> PathBuf {
    #[cfg(unix)]
    {
        resolve_allowlisted_binary(
            "git",
            &[
                "/usr/bin/git",
                "/opt/homebrew/bin/git",
                "/usr/local/bin/git",
            ],
            &[],
            false,
        )
        .unwrap_or_else(|| PathBuf::from("/usr/bin/git"))
    }
    #[cfg(windows)]
    {
        let mut candidates = vec![
            PathBuf::from(r"C:\Program Files\Git\cmd\git.exe"),
            PathBuf::from(r"C:\Program Files (x86)\Git\cmd\git.exe"),
        ];
        if let Some(local_app_data) = env::var_os("LOCALAPPDATA").filter(|s| !s.is_empty()) {
            candidates.push(
                PathBuf::from(local_app_data)
                    .join("Programs")
                    .join("Git")
                    .join("cmd")
                    .join("git.exe"),
            );
        }
        candidates
            .into_iter()
            .find(|p| p.is_file())
            .unwrap_or_else(|| PathBuf::from("git.exe"))
    }
}

pub fn resolve_ssh_binary(tool: &str) -> Result<PathBuf, AppError> {
    if !ALLOWED_SSH_TOOLS.contains(&tool) {
        return Err(AppError::InvalidPath(format!(
            "SSH tool '{tool}' is not in the allowlist"
        )));
    }
    #[cfg(unix)]
    {
        let candidate = PathBuf::from("/usr/bin").join(tool);
        if candidate.is_file() {
            Ok(candidate)
        } else {
            Ok(PathBuf::from(tool))
        }
    }
    #[cfg(windows)]
    {
        let candidate = PathBuf::from(r"C:\Windows\System32\OpenSSH").join(format!("{tool}.exe"));
        if candidate.is_file() {
            Ok(candidate)
        } else {
            Ok(PathBuf::from(format!("{tool}.exe")))
        }
    }
}

pub fn resolve_gh_binary() -> Option<PathBuf> {
    let found = resolve_allowlisted_binary(
        "gh",
        &["/opt/homebrew/bin/gh", "/usr/local/bin/gh", "/usr/bin/gh"],
        &[
            r"C:\Program Files\GitHub CLI\gh.exe",
            r"C:\Program Files (x86)\GitHub CLI\gh.exe",
        ],
        false,
    );
    #[cfg(windows)]
    if found.is_none() {
        let local_app_data = env::var_os("LOCALAPPDATA")?;
        let candidate = PathBuf::from(local_app_data)
            .join("Programs")
            .join("GitHub CLI")
            .join("gh.exe");
        return candidate.is_file().then_some(candidate);
    }
    found
}

/// The Spec Kit CLI (`uv tool install specify-cli` puts it in
/// `~/.local/bin`). Discovery only runs `specify --version` (SC-05); the
/// previewed, user-confirmed actions are in `specs::speckit_actions` (SC-13).
pub fn resolve_specify_binary() -> Option<PathBuf> {
    resolve_allowlisted_binary(
        "specify",
        &[
            "/opt/homebrew/bin/specify",
            "/usr/local/bin/specify",
            "/usr/bin/specify",
        ],
        &[],
        true,
    )
}

pub fn resolve_rg_binary() -> Option<PathBuf> {
    let found = resolve_allowlisted_binary(
        "rg",
        &["/opt/homebrew/bin/rg", "/usr/local/bin/rg", "/usr/bin/rg"],
        &[r"C:\Program Files\ripgrep\rg.exe"],
        false,
    );
    #[cfg(windows)]
    if found.is_none() {
        return user_home_dir()
            .map(|h| h.join(".cargo").join("bin").join("rg.exe"))
            .filter(|p| p.is_file());
    }
    found
}

pub fn null_config_path() -> &'static str {
    #[cfg(windows)]
    {
        "NUL"
    }
    #[cfg(not(windows))]
    {
        "/dev/null"
    }
}

pub fn open_url_in_browser(url: &str) -> Result<(), AppError> {
    #[cfg(target_os = "macos")]
    let status = Command::new("/usr/bin/open")
        .arg(url)
        .status()
        .map_err(|e| AppError::Io(format!("Failed to open browser: {e}")))?;

    #[cfg(target_os = "linux")]
    let status = Command::new("/usr/bin/xdg-open")
        .arg(url)
        .status()
        .map_err(|e| AppError::Io(format!("Failed to open browser: {e}")))?;

    #[cfg(target_os = "windows")]
    let status = {
        let rundll = PathBuf::from(r"C:\Windows\System32\rundll32.exe");
        let bin = if rundll.is_file() {
            rundll
        } else {
            PathBuf::from("rundll32.exe")
        };
        Command::new(bin)
            .args(["url.dll,FileProtocolHandler", url])
            .status()
            .map_err(|e| AppError::Io(format!("Failed to open browser: {e}")))?
    };

    if status.success() {
        Ok(())
    } else {
        Err(AppError::Io("Browser open command failed".into()))
    }
}

/// Shows a directory in the system file manager (Finder, Explorer, or the
/// desktop's default). On macOS `open -R` reveals it in its parent, so a
/// folder that happens to be an app bundle is never launched.
pub fn reveal_in_file_manager(dir: &std::path::Path) -> Result<(), AppError> {
    if !dir.is_dir() {
        return Err(AppError::InvalidPath("Folder no longer exists".into()));
    }

    #[cfg(target_os = "windows")]
    {
        let explorer = PathBuf::from(r"C:\Windows\explorer.exe");
        let bin = if explorer.is_file() {
            explorer
        } else {
            PathBuf::from("explorer.exe")
        };
        // Explorer exits with 1 even on success, so only spawn failures count.
        Command::new(bin)
            .arg(dir)
            .spawn()
            .map_err(|e| AppError::Io(format!("Failed to open Explorer: {e}")))?;
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        #[cfg(target_os = "macos")]
        let mut cmd = {
            let mut c = Command::new("/usr/bin/open");
            c.arg("-R");
            c
        };
        #[cfg(not(target_os = "macos"))]
        let mut cmd = Command::new("/usr/bin/xdg-open");
        let status = cmd
            .arg(dir)
            .status()
            .map_err(|e| AppError::Io(format!("Failed to open file manager: {e}")))?;
        if status.success() {
            Ok(())
        } else {
            Err(AppError::Io("File manager open command failed".into()))
        }
    }
}

pub fn terminate_process_group(pid: u32, force: bool) {
    #[cfg(unix)]
    {
        let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
        let raw_pid = pid as libc::pid_t;
        // SAFETY: Sending termination signal to child PID / process group owned by this app.
        unsafe {
            libc::kill(-raw_pid, sig);
            libc::kill(raw_pid, sig);
        }
    }
    #[cfg(windows)]
    {
        let pid_str = pid.to_string();
        let mut args = vec!["/PID", &pid_str, "/T"];
        if force {
            args.push("/F");
        }
        let taskkill = PathBuf::from(r"C:\Windows\System32\taskkill.exe");
        let bin = if taskkill.is_file() {
            taskkill
        } else {
            PathBuf::from("taskkill.exe")
        };
        let _ = Command::new(bin)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (pid, force);
    }
}

/// Resolves a Node.js binary for test suites across PATH, NVM, Homebrew, and Windows.
pub fn resolve_node_binary() -> PathBuf {
    if let Ok(env_bin) = env::var("NODE_BIN") {
        let p = PathBuf::from(env_bin);
        if p.is_file() {
            return p;
        }
    }
    #[cfg(windows)]
    let bin_name = "node.exe";
    #[cfg(not(windows))]
    let bin_name = "node";

    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            let candidate = dir.join(bin_name);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    if let Some(home) = user_home_dir() {
        let nvm_versions = home.join(".nvm").join("versions").join("node");
        if let Ok(entries) = std::fs::read_dir(nvm_versions) {
            let mut versions: Vec<PathBuf> = entries
                .flatten()
                .map(|e| {
                    #[cfg(windows)]
                    {
                        e.path().join("node.exe")
                    }
                    #[cfg(not(windows))]
                    {
                        e.path().join("bin").join("node")
                    }
                })
                .filter(|p| p.is_file())
                .collect();
            versions.sort();
            if let Some(latest) = versions.pop() {
                return latest;
            }
        }
    }
    resolve_allowlisted_binary(
        "node",
        &[
            "/opt/homebrew/bin/node",
            "/usr/local/bin/node",
            "/usr/bin/node",
        ],
        &[r"C:\Program Files\nodejs\node.exe"],
        false,
    )
    .unwrap_or_else(|| PathBuf::from(bin_name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_config_path_matches_os() {
        #[cfg(windows)]
        assert_eq!(null_config_path(), "NUL");
        #[cfg(not(windows))]
        assert_eq!(null_config_path(), "/dev/null");
    }

    #[test]
    fn ssh_binary_rejects_non_allowlisted_tools() {
        let err = resolve_ssh_binary("sh").expect_err("non-allowlisted tool must fail");
        assert_eq!(err.code(), "INVALID_PATH");

        let traversal = resolve_ssh_binary("../ssh").expect_err("traversal must fail");
        assert_eq!(traversal.code(), "INVALID_PATH");

        for tool in ["ssh", "sftp", "ssh-keyscan", "ssh-keygen"] {
            let resolved = resolve_ssh_binary(tool).expect("allowlisted tool succeeds");
            assert!(resolved.to_string_lossy().contains(tool));
        }
    }

    #[test]
    fn allowlisted_binary_rejects_unsafe_names_and_resolves_git() {
        assert!(resolve_allowlisted_binary("../bad", &[], &[], true).is_none());
        assert!(resolve_allowlisted_binary("a/b", &[], &[], true).is_none());
        assert!(resolve_allowlisted_binary("a\\b", &[], &[], true).is_none());
        assert!(resolve_allowlisted_binary("", &[], &[], true).is_none());

        let git = resolve_git_binary();
        assert!(git.to_string_lossy().to_ascii_lowercase().contains("git"));
    }
}
