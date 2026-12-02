//! Reads this Mac's tailnet name from `tailscale status --json` to prefill
//! the public URL. Fixed binary locations and arguments; never changes
//! Tailscale configuration (the user runs `tailscale serve` themselves).

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const CANDIDATES: &[&str] = &[
    "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
    "/opt/homebrew/bin/tailscale",
    "/usr/local/bin/tailscale",
];
const TIMEOUT: Duration = Duration::from_secs(4);
const MAX_OUTPUT: u64 = 2 * 1024 * 1024;

/// `https://<name>.ts.net` for this machine, if Tailscale is installed,
/// running and has a MagicDNS name.
pub fn detect_public_url() -> Option<String> {
    let bin = CANDIDATES.iter().find(|p| Path::new(p).is_file())?;
    // `--peers=false` keeps the output small (a few KB instead of tens of
    // KB per tailnet device).
    let child = Command::new(bin)
        .args(["status", "--json", "--peers=false"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let out = read_with_timeout(child, TIMEOUT)?;
    url_from_status(&out)
}

/// Reads stdout while the process runs. Waiting for exit first deadlocks
/// once the output outgrows the pipe buffer (64 KB on macOS): the child
/// blocks on write and never exits.
fn read_with_timeout(mut child: Child, timeout: Duration) -> Option<String> {
    let stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut out = String::new();
        let ok = stdout.take(MAX_OUTPUT).read_to_string(&mut out).is_ok();
        let _ = tx.send(ok.then_some(out));
    });
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    rx.recv_timeout(timeout).ok().flatten()
}

/// Pulls `Self.DNSName` ("mac.tail1234.ts.net.") out of the status JSON.
pub fn url_from_status(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let name = v
        .get("Self")?
        .get("DNSName")?
        .as_str()?
        .trim_end_matches('.');
    crate::storage::remote_validate_public_url(Some(&format!("https://{name}")))
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_magicdns_name() {
        let json = r#"{"Self":{"DNSName":"My-Mac.tail1234.ts.net.","HostName":"My-Mac"}}"#;
        assert_eq!(
            url_from_status(json),
            Some("https://my-mac.tail1234.ts.net".into())
        );
        assert_eq!(url_from_status(r#"{"Self":{"DNSName":""}}"#), None);
        assert_eq!(url_from_status("not json"), None);
    }

    #[test]
    fn large_output_does_not_deadlock() {
        // ~200 KB, well past the 64 KB pipe buffer.
        let child = Command::new("/bin/sh")
            .args(["-c", "head -c 200000 /dev/zero | tr '\\0' x"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = read_with_timeout(child, Duration::from_secs(4)).unwrap();
        assert_eq!(out.len(), 200_000);
    }
}
