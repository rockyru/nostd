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

const MAX_SSH_OUTPUT_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone)]
pub struct SshTarget {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub identity_file: PathBuf,
    pub known_hosts_file: PathBuf,
    pub timeout_secs: u64,
}

pub fn build_ssh_metrics_args(target: &SshTarget) -> Result<Vec<String>, AppError> {
    validate_hostname(&target.host)?;
    validate_username(&target.username)?;
    validate_port(target.port)?;

    let known_hosts = target
        .known_hosts_file
        .to_str()
        .ok_or_else(|| AppError::InvalidPath("Invalid known_hosts path".into()))?;
    let identity = target
        .identity_file
        .to_str()
        .ok_or_else(|| AppError::InvalidPath("Invalid identity file path".into()))?;

    let timeout = target.timeout_secs.clamp(2, 60);

    Ok(vec![
        "-F".to_string(),
        "/dev/null".to_string(),
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "StrictHostKeyChecking=yes".to_string(),
        "-o".to_string(),
        format!("UserKnownHostsFile={known_hosts}"),
        "-o".to_string(),
        "ForwardAgent=no".to_string(),
        "-o".to_string(),
        "ClearAllForwardings=yes".to_string(),
        "-o".to_string(),
        format!("ConnectTimeout={timeout}"),
        "-i".to_string(),
        identity.to_string(),
        "-p".to_string(),
        target.port.to_string(),
        "--".to_string(),
        format!("{}@{}", target.username, target.host),
        LINUX_READONLY_METRICS_CMD.to_string(),
    ])
}

pub fn collect_remote_metrics(target: &SshTarget) -> Result<LinuxMetricsSnapshot, AppError> {
    let args = build_ssh_metrics_args(target)?;
    let mut child = Command::new("/usr/bin/ssh")
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AppError::SshError(format!("Failed spawning /usr/bin/ssh: {e}")))?;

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
                    return Err(AppError::Timeout("SSH metrics collection timed out".into()));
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

    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    parse_linux_metrics_snapshot(&stdout_raw, now_ms)
}

fn read_bounded(reader: &mut dyn Read, max_bytes: usize) -> String {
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
            identity_file: PathBuf::from("/tmp/key"),
            known_hosts_file: PathBuf::from("/tmp/known_hosts"),
            timeout_secs: 5,
        };
        let args = build_ssh_metrics_args(&target).expect("valid args");
        assert!(args.contains(&"StrictHostKeyChecking=yes".to_string()));
        assert!(args.contains(&"ForwardAgent=no".to_string()));
        assert!(args.contains(&"ClearAllForwardings=yes".to_string()));
        assert!(args.contains(&"--".to_string()));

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
