use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use uuid::Uuid;

use crate::agents::redaction::redact_secrets;
use crate::error::AppError;
use crate::ssh::client::{append_hardened_ssh_transport_args, read_bounded, SshTarget};

const MAX_SFTP_OUTPUT_BYTES: usize = 512 * 1024;
const MAX_SFTP_UPLOAD_BYTES: u64 = 25 * 1024 * 1024;

const PROTECTED_SYSTEM_PATHS: &[&str] = &[
    "/", "/bin", "/boot", "/dev", "/etc", "/lib", "/lib64", "/proc", "/root", "/sbin", "/sys",
    "/usr",
];

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SftpEntry {
    pub name: String,
    pub remote_path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub permissions: String,
    pub size_bytes: u64,
    pub modified_label: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SftpTransferResult {
    pub local_path: String,
    pub remote_path: String,
    pub bytes_transferred: u64,
    pub atomic_rename: bool,
}

pub fn validate_remote_path(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || !trimmed.starts_with('/')
        || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err(AppError::InvalidPath(format!(
            "Remote path must be an absolute path without control characters: {raw}"
        )));
    }

    let mut segments = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(AppError::PathEscape(format!(
                "Remote path cannot contain '..' segments: {raw}"
            )));
        }
        segments.push(seg);
    }

    if segments.is_empty() {
        Ok("/".to_string())
    } else {
        Ok(format!("/{}", segments.join("/")))
    }
}

pub fn ensure_not_protected_system_path(clean_path: &str) -> Result<(), AppError> {
    if PROTECTED_SYSTEM_PATHS.contains(&clean_path) {
        return Err(AppError::PathEscape(format!(
            "Refusing destructive or write operation on protected system path: {clean_path}"
        )));
    }
    Ok(())
}

pub fn sftp_quote(arg: &str) -> Result<String, AppError> {
    if arg.bytes().any(|b| b == 0 || b == b'\n' || b == b'\r') {
        return Err(AppError::InvalidPath(
            "SFTP argument contains forbidden control characters".into(),
        ));
    }
    let escaped = arg.replace('\\', "\\\\").replace('"', "\\\"");
    Ok(format!("\"{escaped}\""))
}

pub fn sftp_list_dir(target: &SshTarget, remote_path: &str) -> Result<Vec<SftpEntry>, AppError> {
    let clean_dir = validate_remote_path(remote_path)?;
    let quoted = sftp_quote(&clean_dir)?;
    let batch = format!("ls -la {quoted}\n");
    let stdout = run_sftp_batch(target, &batch, 20)?;
    Ok(parse_sftp_ls_output(&clean_dir, &stdout))
}

pub fn sftp_mkdir(target: &SshTarget, remote_path: &str) -> Result<String, AppError> {
    let clean_path = validate_remote_path(remote_path)?;
    ensure_not_protected_system_path(&clean_path)?;
    let quoted = sftp_quote(&clean_path)?;
    run_sftp_batch(target, &format!("mkdir {quoted}\n"), 20)?;
    Ok(clean_path)
}

pub fn sftp_rename(target: &SshTarget, from_path: &str, to_path: &str) -> Result<String, AppError> {
    let clean_from = validate_remote_path(from_path)?;
    let clean_to = validate_remote_path(to_path)?;
    ensure_not_protected_system_path(&clean_from)?;
    ensure_not_protected_system_path(&clean_to)?;

    let batch = format!(
        "rename {} {}\n",
        sftp_quote(&clean_from)?,
        sftp_quote(&clean_to)?
    );
    run_sftp_batch(target, &batch, 20)?;
    Ok(clean_to)
}

pub fn sftp_download(
    target: &SshTarget,
    remote_path: &str,
    local_dest: &Path,
) -> Result<SftpTransferResult, AppError> {
    let clean_remote = validate_remote_path(remote_path)?;
    let parent = local_dest
        .parent()
        .ok_or_else(|| AppError::InvalidPath("Download target has no parent directory".into()))?;
    fs::create_dir_all(parent)?;

    let tmp_path = parent.join(format!(".nostd-sftp-tmp-{}", Uuid::new_v4()));
    let tmp_str = tmp_path
        .to_str()
        .ok_or_else(|| AppError::InvalidPath("Invalid local temp download path".into()))?;

    let batch = format!(
        "get {} {}\n",
        sftp_quote(&clean_remote)?,
        sftp_quote(tmp_str)?
    );
    let transfer_res = (|| -> Result<u64, AppError> {
        run_sftp_batch(target, &batch, 60)?;
        let file = fs::File::open(&tmp_path)?;
        file.sync_all()?;
        let bytes = file.metadata()?.len();
        drop(file);
        fs::rename(&tmp_path, local_dest)?;
        Ok(bytes)
    })();

    match transfer_res {
        Ok(bytes_transferred) => Ok(SftpTransferResult {
            local_path: local_dest.to_string_lossy().to_string(),
            remote_path: clean_remote,
            bytes_transferred,
            atomic_rename: true,
        }),
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            Err(err)
        }
    }
}

pub fn sftp_upload(
    target: &SshTarget,
    local_src: &Path,
    remote_dest: &str,
    overwrite: bool,
) -> Result<SftpTransferResult, AppError> {
    let clean_dest = validate_remote_path(remote_dest)?;
    ensure_not_protected_system_path(&clean_dest)?;

    let meta = fs::metadata(local_src)?;
    if !meta.is_file() {
        return Err(AppError::InvalidPath(format!(
            "Upload source is not a regular file: {}",
            local_src.display()
        )));
    }
    if meta.len() > MAX_SFTP_UPLOAD_BYTES {
        return Err(AppError::FileTooLarge {
            max_bytes: MAX_SFTP_UPLOAD_BYTES,
            actual_bytes: meta.len(),
        });
    }

    let local_str = local_src
        .to_str()
        .ok_or_else(|| AppError::InvalidPath("Invalid local upload source path".into()))?;

    let exists = remote_path_exists(target, &clean_dest)?;
    if exists && !overwrite {
        return Err(AppError::FileConflict {
            relative_path: clean_dest,
            disk_modified_ms: None,
            expected_modified_ms: None,
        });
    }

    let parent_dir = remote_parent_dir(&clean_dest);
    let remote_tmp = join_remote_path(parent_dir, &format!(".nostd-upload-{}", Uuid::new_v4()));

    let q_local = sftp_quote(local_str)?;
    let q_tmp = sftp_quote(&remote_tmp)?;
    let q_dest = sftp_quote(&clean_dest)?;

    let upload_res = (|| -> Result<bool, AppError> {
        run_sftp_batch(target, &format!("put {q_local} {q_tmp}\n"), 60)?;

        if exists && overwrite {
            // SFTP POSIX rename can fail across destinations when overwriting in some setups;
            // explicit rm + rename preserves atomic temp staging, with best-effort cleanup on failure.
            run_sftp_batch(
                target,
                &format!("-rm {q_dest}\nrename {q_tmp} {q_dest}\n"),
                30,
            )?;
            Ok(false)
        } else {
            run_sftp_batch(target, &format!("rename {q_tmp} {q_dest}\n"), 30)?;
            Ok(true)
        }
    })();

    match upload_res {
        Ok(atomic_rename) => Ok(SftpTransferResult {
            local_path: local_src.to_string_lossy().to_string(),
            remote_path: clean_dest,
            bytes_transferred: meta.len(),
            atomic_rename,
        }),
        Err(err) => {
            let _ = run_sftp_batch(target, &format!("-rm {q_tmp}\n"), 10);
            Err(err)
        }
    }
}

fn remote_path_exists(target: &SshTarget, clean_remote: &str) -> Result<bool, AppError> {
    let quoted = sftp_quote(clean_remote)?;
    let parent = remote_parent_dir(clean_remote);
    let file_name = clean_remote.rsplit('/').next().unwrap_or("");
    if file_name.is_empty() {
        return Ok(true);
    }
    let quoted_parent = sftp_quote(parent)?;
    let out = run_sftp_batch(target, &format!("ls -la {quoted_parent}\n"), 20)?;
    let entries = parse_sftp_ls_output(parent, &out);
    if entries.iter().any(|e| e.remote_path == clean_remote) {
        return Ok(true);
    }
    // Also fallback check direct ls in case parent listing is restricted
    Ok(run_sftp_batch(target, &format!("ls -ld {quoted}\n"), 10).is_ok())
}

fn remote_parent_dir(clean_remote: &str) -> &str {
    match clean_remote.rfind('/') {
        Some(0) | None => "/",
        Some(idx) => &clean_remote[..idx],
    }
}

fn join_remote_path(dir: &str, name: &str) -> String {
    if dir == "/" {
        format!("/{name}")
    } else {
        format!("{dir}/{name}")
    }
}

pub fn run_sftp_batch(
    target: &SshTarget,
    batch_script: &str,
    timeout_secs: u64,
) -> Result<String, AppError> {
    let mut args = vec!["-b".to_string(), "-".to_string()];
    append_hardened_ssh_transport_args(&mut args, target, "-P")?;
    args.push("--".to_string());
    args.push(format!("{}@{}", target.username, target.host));

    let sftp_bin = crate::platform::resolve_ssh_binary("sftp")?;
    let mut child = Command::new(&sftp_bin)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AppError::SshError(format!("Failed spawning {}: {e}", sftp_bin.display())))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(batch_script.as_bytes())?;
    }

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| AppError::SshError("Missing SFTP stdout pipe".into()))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| AppError::SshError("Missing SFTP stderr pipe".into()))?;

    let out_handle = thread::spawn(move || read_bounded(&mut stdout, MAX_SFTP_OUTPUT_BYTES));
    let err_handle = thread::spawn(move || read_bounded(&mut stderr, MAX_SFTP_OUTPUT_BYTES));

    let effective_timeout = timeout_secs.max(target.timeout_secs).clamp(3, 120);
    let deadline = Instant::now() + Duration::from_secs(effective_timeout);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(AppError::Timeout("SFTP operation timed out".into()));
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(AppError::SshError(format!("SFTP wait error: {e}"))),
        }
    };

    let stdout_raw = out_handle.join().unwrap_or_default();
    let stderr_raw = redact_secrets(&err_handle.join().unwrap_or_default());

    if !status.success() {
        if stderr_raw.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
            return Err(AppError::HostKeyChanged(stderr_raw));
        }
        return Err(AppError::SshError(format!(
            "SFTP exited with status {status}: {stderr_raw}"
        )));
    }

    Ok(stdout_raw)
}

pub fn parse_sftp_ls_output(parent_dir: &str, raw: &str) -> Vec<SftpEntry> {
    let mut entries = Vec::new();
    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with("sftp>") || trimmed.starts_with("total ") {
            continue;
        }
        let Some((cols, remainder)) = split_columns(trimmed, 8) else {
            continue;
        };
        let perms = cols[0];
        if !matches!(
            perms.chars().next(),
            Some('-' | 'd' | 'l' | 'c' | 'b' | 'p' | 's')
        ) {
            continue;
        }
        let size_bytes = cols[4].parse::<u64>().unwrap_or(0);
        let modified_label = format!("{} {} {}", cols[5], cols[6], cols[7]);
        let is_dir = perms.starts_with('d');
        let is_symlink = perms.starts_with('l');

        let clean_name = if is_symlink {
            remainder
                .split(" -> ")
                .next()
                .unwrap_or(remainder)
                .trim_end()
        } else {
            remainder.trim_end()
        };

        if clean_name.is_empty() || clean_name == "." || clean_name == ".." {
            continue;
        }

        entries.push(SftpEntry {
            name: clean_name.to_string(),
            remote_path: join_remote_path(parent_dir, clean_name),
            is_dir,
            is_symlink,
            permissions: perms.to_string(),
            size_bytes,
            modified_label,
        });
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    entries
}

fn split_columns(line: &str, count: usize) -> Option<(Vec<&str>, &str)> {
    let mut cols = Vec::with_capacity(count);
    let mut rest = line;
    for _ in 0..count {
        rest = rest.trim_start();
        if rest.is_empty() {
            return None;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        cols.push(&rest[..end]);
        rest = &rest[end..];
    }
    let remainder = rest.trim_start();
    if remainder.is_empty() {
        None
    } else {
        Some((cols, remainder))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_remote_paths_and_blocks_protected_system_paths() {
        assert_eq!(
            validate_remote_path("/var/www//app/").unwrap(),
            "/var/www/app"
        );
        assert_eq!(validate_remote_path("/").unwrap(), "/");
        assert_eq!(
            validate_remote_path("/var/www/../etc").unwrap_err().code(),
            "PATH_ESCAPE"
        );
        assert_eq!(
            validate_remote_path("relative/path").unwrap_err().code(),
            "INVALID_PATH"
        );
        assert_eq!(
            validate_remote_path("/tmp/bad\nrm").unwrap_err().code(),
            "INVALID_PATH"
        );

        assert_eq!(
            ensure_not_protected_system_path("/etc").unwrap_err().code(),
            "PATH_ESCAPE"
        );
        assert_eq!(
            ensure_not_protected_system_path("/").unwrap_err().code(),
            "PATH_ESCAPE"
        );
        assert!(ensure_not_protected_system_path("/var/www/app").is_ok());
    }

    #[test]
    fn quotes_sftp_arguments_safely() {
        assert_eq!(
            sftp_quote("/var/www/my file.txt").unwrap(),
            "\"/var/www/my file.txt\""
        );
        assert_eq!(sftp_quote("/tmp/a\"b\\c").unwrap(), "\"/tmp/a\\\"b\\\\c\"");
        assert!(sftp_quote("/tmp/bad\nline").is_err());
    }

    #[test]
    fn parses_sftp_ls_output_with_spaces_and_symlinks() {
        let sample = "\
sftp> ls -la \"/var/www\"
drwxr-xr-x    2 root     root          4096 Nov 26 14:00 .
drwxr-xr-x    4 root     root          4096 Nov 26 14:00 ..
drwxr-xr-x    3 deploy   deploy        4096 Nov 26 14:01 releases
-rw-r--r--    1 deploy   deploy        2048 Nov 26 14:02 my config.env
lrwxrwxrwx    1 deploy   deploy          18 Nov 26 14:03 current -> /var/www/releases/1
";
        let entries = parse_sftp_ls_output("/var/www", sample);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].name, "releases");
        assert!(entries[0].is_dir);
        assert_eq!(entries[1].name, "current");
        assert!(entries[1].is_symlink);
        assert_eq!(entries[1].remote_path, "/var/www/current");
        assert_eq!(entries[2].name, "my config.env");
        assert_eq!(entries[2].size_bytes, 2048);
    }
}
