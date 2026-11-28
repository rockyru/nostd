//! Server configuration loading (synthetic evaluation fixture).

use std::env;

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub listen_port: u16,
    pub database_url: String,
    pub log_level: String,
}

/// Reads configuration from environment variables with defaults.
pub fn load_config() -> ServerConfig {
    ServerConfig {
        listen_port: env::var("PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(8080),
        database_url: env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite://app.db".into()),
        log_level: env::var("LOG_LEVEL").unwrap_or_else(|_| "info".into()),
    }
}
