//! Opt-in context index (SC-07 / CE-02, ADR 0003 §6 and §9).
//!
//! Plain Rust without Tauri types so it can later move to a
//! `nostd-context-*` crate; the IPC glue lives in `commands/context.rs`.
//! Callers pass roots already resolved through
//! `workspace::scope::resolve_scope`; nothing here accepts frontend paths.

pub mod chunk;
pub mod cli;
pub mod db;
pub mod indexer;
pub mod memory;
pub mod package;
pub mod policy;
pub mod retrieve;
pub mod search;
pub mod service;
pub mod watch;

pub use service::{
    ContextIndexStatus, ContextProgress, ContextRepoStatus, ContextService, RootRef,
};

use sha2::{Digest, Sha256};

/// Lower-case hex SHA-256 (file and chunk content hashes).
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

#[cfg(test)]
mod retrieve_tests;
#[cfg(test)]
mod tests;
