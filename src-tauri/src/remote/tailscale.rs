//! Reads this Mac's tailnet name from `tailscale status --json` to prefill
//! the public URL. Fixed binary locations and arguments; never changes
//! Tailscale configuration (the user runs `tailscale serve` themselves).

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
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
    let mut child = Command::new(bin)
        .args(["status", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < TIMEOUT => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut out = String::new();
    child
        .stdout
        .take()?
        .take(MAX_OUTPUT)
        .read_to_string(&mut out)
        .ok()?;
    url_from_status(&out)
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
}
