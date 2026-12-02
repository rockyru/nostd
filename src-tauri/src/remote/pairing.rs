//! One-time pairing codes: 6 digits, 2 minutes, single use, invalidated
//! after a handful of wrong guesses.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::error::AppError;

pub const PAIRING_TTL: Duration = Duration::from_secs(120);
const MAX_WRONG_ATTEMPTS: u8 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairError {
    /// No code is active (never started, used, cancelled or locked out).
    NoActiveCode,
    Expired,
    Wrong,
}

struct ActiveCode {
    code: String,
    expires_at: Instant,
    wrong_attempts: u8,
}

#[derive(Default)]
pub struct PairingState {
    active: Mutex<Option<ActiveCode>>,
}

fn random_code() -> Result<String, AppError> {
    // Rejection sampling keeps the six digits uniform.
    const LIMIT: u32 = u32::MAX - (u32::MAX % 1_000_000);
    loop {
        let mut b = [0u8; 4];
        getrandom::fill(&mut b)
            .map_err(|e| AppError::AgentError(format!("No secure randomness: {e}")))?;
        let n = u32::from_le_bytes(b);
        if n < LIMIT {
            return Ok(format!("{:06}", n % 1_000_000));
        }
    }
}

/// Compares without stopping at the first differing byte.
fn constant_time_eq(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

impl PairingState {
    /// Starts a new code, replacing any active one.
    pub fn start(&self) -> Result<String, AppError> {
        self.start_with_ttl(PAIRING_TTL)
    }

    fn start_with_ttl(&self, ttl: Duration) -> Result<String, AppError> {
        let code = random_code()?;
        let mut active = self
            .active
            .lock()
            .map_err(|_| AppError::AgentError("Pairing lock poisoned".into()))?;
        *active = Some(ActiveCode {
            code: code.clone(),
            expires_at: Instant::now() + ttl,
            wrong_attempts: 0,
        });
        Ok(code)
    }

    pub fn cancel(&self) {
        if let Ok(mut active) = self.active.lock() {
            *active = None;
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
            .lock()
            .map(|a| a.as_ref().is_some_and(|c| Instant::now() < c.expires_at))
            .unwrap_or(false)
    }

    /// Consumes the code on success. Wrong guesses count; the last allowed
    /// one cancels the code so it cannot be brute forced.
    pub fn try_consume(&self, candidate: &str) -> Result<(), PairError> {
        let mut guard = self.active.lock().map_err(|_| PairError::NoActiveCode)?;
        let Some(active) = guard.as_mut() else {
            return Err(PairError::NoActiveCode);
        };
        if Instant::now() >= active.expires_at {
            *guard = None;
            return Err(PairError::Expired);
        }
        if constant_time_eq(candidate.trim(), &active.code) {
            *guard = None;
            return Ok(());
        }
        active.wrong_attempts += 1;
        if active.wrong_attempts >= MAX_WRONG_ATTEMPTS {
            *guard = None;
        }
        Err(PairError::Wrong)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_is_six_digits_and_single_use() {
        let p = PairingState::default();
        assert_eq!(p.try_consume("000000"), Err(PairError::NoActiveCode));
        let code = p.start().unwrap();
        assert_eq!(code.len(), 6);
        assert!(code.chars().all(|c| c.is_ascii_digit()));
        assert!(p.is_active());
        assert_eq!(p.try_consume(&format!(" {code} ")), Ok(()));
        assert_eq!(p.try_consume(&code), Err(PairError::NoActiveCode));
        assert!(!p.is_active());
    }

    #[test]
    fn wrong_guesses_lock_the_code() {
        let p = PairingState::default();
        let code = p.start().unwrap();
        let wrong = if code == "000000" { "000001" } else { "000000" };
        for _ in 0..MAX_WRONG_ATTEMPTS {
            assert_eq!(p.try_consume(wrong), Err(PairError::Wrong));
        }
        assert_eq!(p.try_consume(&code), Err(PairError::NoActiveCode));
    }

    #[test]
    fn expired_code_is_rejected() {
        let p = PairingState::default();
        let code = p.start_with_ttl(Duration::ZERO).unwrap();
        assert_eq!(p.try_consume(&code), Err(PairError::Expired));
        assert_eq!(p.try_consume(&code), Err(PairError::NoActiveCode));
    }

    #[test]
    fn restart_replaces_and_cancel_clears() {
        let p = PairingState::default();
        let first = p.start().unwrap();
        let second = p.start().unwrap();
        if first != second {
            assert_eq!(p.try_consume(&first), Err(PairError::Wrong));
        }
        p.cancel();
        assert_eq!(p.try_consume(&second), Err(PairError::NoActiveCode));
    }
}
