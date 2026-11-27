use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::agents::redaction::redact_secrets;
use crate::error::AppError;
use crate::ssh::metrics::{
    parse_linux_metrics_snapshot, LinuxMetricsSnapshot, LINUX_READONLY_METRICS_CMD,
};
use crate::ssh::validation::{validate_hostname, validate_port, validate_username};
use crate::storage::ServerProfile;

const MAX_SSH_OUTPUT_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone)]
pub struct SshTarget {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub identity_file: Option<PathBuf>,
    pub known_hosts_file: PathBuf,
    pub timeout_secs: u64,
}

pub fn ssh_target_from_profile(
    profile: &ServerProfile,
    known_hosts_file: PathBuf,
    timeout_secs: u64,
) -> Result<SshTarget, AppError> {
    let identity_file = match profile.auth_mode.as_str() {
        "key_path" => {
            let p = profile
                .identity_file_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    AppError::InvalidPath("Missing identity file path for key_path profile".into())
                })?;
            Some(PathBuf::from(p))
        }
        "agent" => None,
        other => {
            return Err(AppError::InvalidPath(format!(
                "Unsupported auth mode '{other}'"
            )));
        }
    };

    Ok(SshTarget {
        host: profile.host.clone(),
        port: profile.port,
        username: profile.username.clone(),
        identity_file,
        known_hosts_file,
        timeout_secs,
    })
}

pub fn append_hardened_ssh_transport_args(
    args: &mut Vec<String>,
    target: &SshTarget,
    port_flag: &str,
) -> Result<(), AppError> {
    validate_hostname(&target.host)?;
    validate_username(&target.username)?;
    validate_port(target.port)?;

    let known_hosts = target
        .known_hosts_file
        .to_str()
        .ok_or_else(|| AppError::InvalidPath("Invalid known_hosts path".into()))?;
    if known_hosts.contains('"') || known_hosts.contains('\n') || known_hosts.contains('\r') {
        return Err(AppError::InvalidPath(
            "Invalid character in known_hosts path".into(),
        ));
    }
    let timeout = target.timeout_secs.clamp(2, 60);

    args.extend([
        "-F".to_string(),
        crate::platform::null_config_path().to_string(),
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "StrictHostKeyChecking=yes".to_string(),
        "-o".to_string(),
        format!("UserKnownHostsFile=\"{known_hosts}\""),
        "-o".to_string(),
        "ForwardAgent=no".to_string(),
        "-o".to_string(),
        "ClearAllForwardings=yes".to_string(),
        "-o".to_string(),
        format!("ConnectTimeout={timeout}"),
    ]);

    if let Some(ref identity_path) = target.identity_file {
        let identity = identity_path
            .to_str()
            .ok_or_else(|| AppError::InvalidPath("Invalid identity file path".into()))?;
        args.extend([
            "-o".to_string(),
            "IdentitiesOnly=yes".to_string(),
            "-i".to_string(),
            identity.to_string(),
        ]);
    }

    args.extend([port_flag.to_string(), target.port.to_string()]);
    Ok(())
}

pub fn build_ssh_exec_args(target: &SshTarget, remote_cmd: &str) -> Result<Vec<String>, AppError> {
    let mut args = Vec::new();
    append_hardened_ssh_transport_args(&mut args, target, "-p")?;
    args.push("--".to_string());
    args.push(format!("{}@{}", target.username, target.host));
    args.push(remote_cmd.to_string());
    Ok(args)
}

pub fn build_ssh_metrics_args(target: &SshTarget) -> Result<Vec<String>, AppError> {
    build_ssh_exec_args(target, LINUX_READONLY_METRICS_CMD)
}

pub fn build_interactive_ssh_args(target: &SshTarget) -> Result<Vec<String>, AppError> {
    let mut args = Vec::new();
    append_hardened_ssh_transport_args(&mut args, target, "-p")?;
    args.push("-tt".to_string());
    args.push("--".to_string());
    args.push(format!("{}@{}", target.username, target.host));
    Ok(args)
}

pub fn run_ssh_command(target: &SshTarget, remote_cmd: &str) -> Result<String, AppError> {
    let args = build_ssh_exec_args(target, remote_cmd)?;
    let ssh_bin = crate::platform::resolve_ssh_binary("ssh")?;
    let mut child = Command::new(&ssh_bin)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AppError::SshError(format!("Failed spawning {}: {e}", ssh_bin.display())))?;

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| AppError::SshError("Missing SSH stdout pipe".into()))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| AppError::SshError("Missing SSH stderr pipe".into()))?;

    let out_handle = thread::spawn(move || read_bounded(&mut stdout, MAX_SSH_OUTPUT_BYTES));
    let err_handle = thread::spawn(move || read_bounded(&mut stderr, MAX_SSH_OUTPUT_BYTES));

    let deadline = Instant::now() + Duration::from_secs(target.timeout_secs.clamp(2, 60) + 2);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(AppError::Timeout("SSH command execution timed out".into()));
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(AppError::SshError(format!("SSH wait error: {e}"))),
        }
    };

    let stdout_raw = out_handle.join().unwrap_or_default();
    let stderr_raw = redact_secrets(&err_handle.join().unwrap_or_default());

    if !status.success() {
        if stderr_raw.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
            return Err(AppError::HostKeyChanged(stderr_raw));
        }
        return Err(AppError::SshError(format!(
            "SSH exited with status {status}: {stderr_raw}"
        )));
    }

    Ok(redact_secrets(&stdout_raw))
}

pub fn collect_remote_metrics(target: &SshTarget) -> Result<LinuxMetricsSnapshot, AppError> {
    let stdout_raw = run_ssh_command(target, LINUX_READONLY_METRICS_CMD)?;
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    parse_linux_metrics_snapshot(&stdout_raw, now_ms)
}

pub(crate) fn read_bounded(reader: &mut dyn Read, max_bytes: usize) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let remaining = max_bytes.saturating_sub(buf.len());
                if remaining == 0 {
                    break;
                }
                let take = n.min(remaining);
                buf.extend_from_slice(&chunk[..take]);
            }
        }
    }
    String::from_utf8_lossy(&buf).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_hardened_ssh_args_and_rejects_hostile_target() {
        let target = SshTarget {
            host: "127.0.0.1".into(),
            port: 2222,
            username: "nostd".into(),
            identity_file: Some(PathBuf::from("/tmp/key")),
            known_hosts_file: PathBuf::from("/tmp/known_hosts"),
            timeout_secs: 5,
        };
        let args = build_ssh_metrics_args(&target).expect("valid args");
        assert!(args.contains(&"StrictHostKeyChecking=yes".to_string()));
        assert!(args.contains(&"UserKnownHostsFile=\"/tmp/known_hosts\"".to_string()));
        assert!(args.contains(&"ForwardAgent=no".to_string()));
        assert!(args.contains(&"ClearAllForwardings=yes".to_string()));
        assert!(args.contains(&"IdentitiesOnly=yes".to_string()));
        assert!(args.contains(&"-i".to_string()));
        assert!(args.contains(&"--".to_string()));

        let agent_target = SshTarget {
            identity_file: None,
            ..target.clone()
        };
        let agent_args = build_interactive_ssh_args(&agent_target).expect("valid agent args");
        assert!(!agent_args.contains(&"-i".to_string()));
        assert!(agent_args.contains(&"-tt".to_string()));
        assert!(agent_args.contains(&"ForwardAgent=no".to_string()));

        let hostile = SshTarget {
            host: "-oProxyCommand=touch /tmp/pwn".into(),
            ..target
        };
        assert_eq!(
            build_ssh_metrics_args(&hostile).unwrap_err().code(),
            "INVALID_PATH"
        );
    }
}
