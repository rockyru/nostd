//! Remote session control (ADR 0004): a loopback-only HTTP server that lets
//! a paired phone follow agent sessions. The user publishes it to their own
//! tailnet with `tailscale serve`; nostd never binds another interface.
//!
//! RC-1 is read-only: session list, transcript, pending approvals.

mod control;
mod pairing;
mod server;
pub mod tailscale;

use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};

use base64::Engine;
use sha2::{Digest, Sha256};

pub use pairing::{PairError, PairingState, PAIRING_TTL};
pub use server::{router, AssetSource, RemoteNotice, ServerCtx};

use crate::error::AppError;

/// 32 random bytes, URL-safe base64 without padding (43 characters).
pub fn new_device_token() -> Result<String, AppError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|e| AppError::AgentError(format!("No secure randomness: {e}")))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
}

/// Hex SHA-256 of a device token; the only form that is stored.
pub fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Command to publish the loopback port on the user's tailnet over HTTPS.
pub fn tailscale_serve_command(port: u16) -> String {
    format!("tailscale serve --bg --https=443 http://127.0.0.1:{port}")
}

/// `<base>/#pair=<code>`; the fragment never reaches a server or its logs.
pub fn pairing_url(base: &str, code: &str) -> String {
    format!("{}/#pair={code}", base.trim_end_matches('/'))
}

/// SVG QR code for the pairing URL.
pub fn qr_svg(text: &str) -> Result<String, AppError> {
    let code = qrcode::QrCode::new(text.as_bytes())
        .map_err(|e| AppError::InvalidInput(format!("QR code: {e}")))?;
    Ok(code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(220, 220)
        .quiet_zone(true)
        .build())
}

struct RunningServer {
    port: u16,
    shutdown: tokio::sync::oneshot::Sender<()>,
}

/// Owns the server task and the pairing code. Managed as Tauri state.
#[derive(Default)]
pub struct RemoteControlService {
    pairing: Arc<PairingState>,
    server: Mutex<Option<RunningServer>>,
}

impl RemoteControlService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pairing(&self) -> &Arc<PairingState> {
        &self.pairing
    }

    /// Port the server listens on, if it is running.
    pub fn listening_port(&self) -> Option<u16> {
        self.server
            .lock()
            .ok()
            .and_then(|s| s.as_ref().map(|r| r.port))
    }

    /// Binds `127.0.0.1:<port>` and serves `ctx`. Restarts if already running.
    pub fn start(&self, port: u16, ctx: ServerCtx) -> Result<(), AppError> {
        self.stop();
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        // Bind synchronously so "port in use" reaches the caller.
        let listener = TcpListener::bind(addr).map_err(|e| {
            AppError::InvalidInput(format!("Cannot listen on 127.0.0.1:{port}: {e}"))
        })?;
        listener
            .set_nonblocking(true)
            .map_err(|e| AppError::AgentError(format!("Remote server socket: {e}")))?;
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let app = router(ctx);
        tauri::async_runtime::spawn(async move {
            let listener = match tokio::net::TcpListener::from_std(listener) {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("nostd: remote server socket: {e}");
                    return;
                }
            };
            let serve = axum::serve(listener, app).with_graceful_shutdown(async move {
                let _ = rx.await;
            });
            if let Err(e) = serve.await {
                eprintln!("nostd: remote server stopped: {e}");
            }
        });
        if let Ok(mut guard) = self.server.lock() {
            *guard = Some(RunningServer { port, shutdown: tx });
        }
        Ok(())
    }

    pub fn stop(&self) {
        self.pairing.cancel();
        let running = self.server.lock().ok().and_then(|mut s| s.take());
        if let Some(r) = running {
            let _ = r.shutdown.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_random_and_hash_is_stable() {
        let a = new_device_token().unwrap();
        let b = new_device_token().unwrap();
        assert_ne!(a, b);
        assert_eq!(a.len(), 43);
        assert_eq!(hash_token(&a), hash_token(&a));
        assert_eq!(hash_token(&a).len(), 64);
        assert_ne!(hash_token(&a), hash_token(&b));
    }

    #[test]
    fn pairing_url_keeps_code_in_fragment() {
        assert_eq!(
            pairing_url("https://mac.ts.net/", "123456"),
            "https://mac.ts.net/#pair=123456"
        );
    }

    struct NoAssets;
    impl AssetSource for NoAssets {
        fn get(&self, _path: &str) -> Option<(Vec<u8>, String)> {
            None
        }
    }

    fn free_port() -> u16 {
        TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    fn http_status(port: u16, path: &str) -> Option<u16> {
        ureq::get(&format!("http://127.0.0.1:{port}{path}"))
            .config()
            .timeout_global(Some(std::time::Duration::from_secs(2)))
            .http_status_as_error(false)
            .build()
            .call()
            .ok()
            .map(|r| r.status().as_u16())
    }

    #[test]
    fn server_listens_on_loopback_and_stops() {
        let dir = tempfile::tempdir().unwrap();
        let storage =
            Arc::new(crate::storage::StorageService::open_path(&dir.path().join("n.db")).unwrap());
        let service = RemoteControlService::new();
        let ctx = || ServerCtx {
            agents: Arc::new(crate::agents::manager::AgentManager::new()),
            storage: Arc::clone(&storage),
            pairing: Arc::clone(service.pairing()),
            assets: Arc::new(NoAssets),
            on_event: Arc::new(|_| {}),
        };
        let port = free_port();
        service.start(port, ctx()).unwrap();
        assert_eq!(service.listening_port(), Some(port));

        let mut status = None;
        for _ in 0..50 {
            status = http_status(port, "/api/sessions");
            if status.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(status, Some(401));

        // A second listener on the same port fails with a readable error.
        let other = RemoteControlService::new();
        assert!(other.start(port, ctx()).is_err());

        service.pairing().start().unwrap();
        service.stop();
        assert_eq!(service.listening_port(), None);
        assert!(!service.pairing().is_active(), "stopping cancels pairing");
        let mut closed = false;
        for _ in 0..50 {
            if http_status(port, "/api/sessions").is_none() {
                closed = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(closed, "server still answering after stop");
    }

    #[test]
    fn qr_svg_renders() {
        let svg = qr_svg("https://mac.ts.net/#pair=123456").unwrap();
        assert!(svg.contains("<svg"));
    }
}
