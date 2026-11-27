pub mod lsp;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceBudgetLimits {
    pub max_pty_sessions: usize,
    pub max_agent_sessions: usize,
    pub warning_rss_mib: u64,
    pub max_rss_mib: u64,
}

impl Default for ResourceBudgetLimits {
    fn default() -> Self {
        Self {
            max_pty_sessions: 8,
            max_agent_sessions: 4,
            warning_rss_mib: 600,
            max_rss_mib: 1024,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeBudgetSnapshot {
    pub pid: u32,
    pub rss_bytes: u64,
    pub cpu_percent: f64,
    pub active_pty_count: usize,
    pub active_agent_count: usize,
    pub budget_status: String,
    pub limits: ResourceBudgetLimits,
}

pub fn evaluate_budget_status(
    rss_bytes: u64,
    active_pty_count: usize,
    active_agent_count: usize,
    limits: &ResourceBudgetLimits,
) -> String {
    let rss_mib = rss_bytes / (1024 * 1024);
    if rss_mib >= limits.max_rss_mib
        || active_pty_count > limits.max_pty_sessions
        || active_agent_count > limits.max_agent_sessions
    {
        "exceeded".to_string()
    } else if rss_mib >= limits.warning_rss_mib
        || active_pty_count == limits.max_pty_sessions
        || active_agent_count == limits.max_agent_sessions
    {
        "warning".to_string()
    } else {
        "ok".to_string()
    }
}

pub fn sample_process_metrics(_pid: u32) -> (u64, f64) {
    #[cfg(unix)]
    {
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
        if rc == 0 {
            #[cfg(target_os = "macos")]
            let rss_bytes = usage.ru_maxrss.max(0) as u64;
            #[cfg(not(target_os = "macos"))]
            let rss_bytes = (usage.ru_maxrss.max(0) as u64).saturating_mul(1024);
            return (rss_bytes, 0.0);
        }
    }
    (0, 0.0)
}

pub fn collect_runtime_budget(
    active_pty_count: usize,
    active_agent_count: usize,
) -> RuntimeBudgetSnapshot {
    let pid = std::process::id();
    let (rss_bytes, cpu_percent) = sample_process_metrics(pid);
    let limits = ResourceBudgetLimits::default();
    let budget_status =
        evaluate_budget_status(rss_bytes, active_pty_count, active_agent_count, &limits);
    RuntimeBudgetSnapshot {
        pid,
        rss_bytes,
        cpu_percent,
        active_pty_count,
        active_agent_count,
        budget_status,
        limits,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_resource_budget_thresholds() {
        let limits = ResourceBudgetLimits::default();
        assert_eq!(
            evaluate_budget_status(250 * 1024 * 1024, 1, 0, &limits),
            "ok"
        );
        assert_eq!(
            evaluate_budget_status(650 * 1024 * 1024, 1, 0, &limits),
            "warning"
        );
        assert_eq!(
            evaluate_budget_status(1100 * 1024 * 1024, 1, 0, &limits),
            "exceeded"
        );
        assert_eq!(
            evaluate_budget_status(100 * 1024 * 1024, 9, 0, &limits),
            "exceeded"
        );
    }

    #[test]
    fn samples_live_process_rss() {
        let snap = collect_runtime_budget(1, 0);
        assert_eq!(snap.pid, std::process::id());
        #[cfg(unix)]
        assert!(snap.rss_bytes > 0);
    }
}
