use serde::{Deserialize, Serialize};

use crate::agents::protocol::AgentEvent;

pub const CLAUDE_SUBAGENT_SYSTEM_HINT: &str =
    "Workflow optimization: Delegate broad codebase searches and multi-file read-only exploration to lightweight subagents (Task/Explore) so the main context stays compact. Batch independent read, search, and edit tool calls in parallel.";

pub const CLAUDE_PARALLEL_SUBAGENT_SYSTEM_HINT: &str =
    "Workflow optimization: Prioritize speed by batching independent read, search, and verification calls in parallel and delegating broad read-only lookups to fast subagents (Task/Explore).";

pub const CONCISE_HTTP_SYSTEM_PROMPT: &str =
    "You are a concise software engineering assistant inside nostd. Give direct, accurate answers and minimal diffs without unnecessary preamble or repetition.";

/// Configurable per-provider workflow and token-efficiency defaults.
/// Stored in `AppSettings` (`SQLite`) and optionally overridden via `nostd.yaml`.
/// All optimizations stay strictly within the user's chosen provider (zero cross-provider chaining).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentWorkflowConfig {
    pub enabled: bool,
    pub profile: String,
    pub antigravity_prefer_orchestrator: bool,
    pub antigravity_model_hint: String,
    pub claude_subagent_hints: bool,
    pub claude_fallback_model: Option<String>,
    pub adaptive_effort: bool,
    pub http_max_history_messages: u16,
    pub http_concise_system_prompt: bool,
    pub compact_suggest_pct: u8,
}

impl Default for AgentWorkflowConfig {
    fn default() -> Self {
        Self::preset("balanced")
    }
}

impl AgentWorkflowConfig {
    pub fn preset(profile: &str) -> Self {
        match profile {
            "performance" => Self {
                enabled: true,
                profile: "performance".to_string(),
                antigravity_prefer_orchestrator: true,
                antigravity_model_hint: "flash".to_string(),
                claude_subagent_hints: true,
                claude_fallback_model: None,
                adaptive_effort: true,
                http_max_history_messages: 16,
                http_concise_system_prompt: true,
                compact_suggest_pct: 70,
            },
            "economy" | "max-savings" => Self {
                enabled: true,
                profile: "economy".to_string(),
                antigravity_prefer_orchestrator: true,
                antigravity_model_hint: "orchestrator".to_string(),
                claude_subagent_hints: true,
                claude_fallback_model: None,
                adaptive_effort: true,
                http_max_history_messages: 12,
                http_concise_system_prompt: true,
                compact_suggest_pct: 60,
            },
            "precision" | "max-capability" => Self {
                enabled: true,
                profile: "precision".to_string(),
                antigravity_prefer_orchestrator: true,
                antigravity_model_hint: "orchestrator".to_string(),
                claude_subagent_hints: true,
                claude_fallback_model: None,
                adaptive_effort: true,
                http_max_history_messages: 40,
                http_concise_system_prompt: true,
                compact_suggest_pct: 85,
            },
            "manual" => Self {
                enabled: false,
                profile: "manual".to_string(),
                antigravity_prefer_orchestrator: false,
                antigravity_model_hint: "orchestrator".to_string(),
                claude_subagent_hints: false,
                claude_fallback_model: None,
                adaptive_effort: false,
                http_max_history_messages: 0,
                http_concise_system_prompt: false,
                compact_suggest_pct: 85,
            },
            "custom" => Self {
                enabled: true,
                profile: "custom".to_string(),
                antigravity_prefer_orchestrator: true,
                antigravity_model_hint: "orchestrator".to_string(),
                claude_subagent_hints: true,
                claude_fallback_model: None,
                adaptive_effort: true,
                http_max_history_messages: 20,
                http_concise_system_prompt: true,
                compact_suggest_pct: 75,
            },
            _ => Self {
                enabled: true,
                profile: "balanced".to_string(),
                antigravity_prefer_orchestrator: true,
                antigravity_model_hint: "orchestrator".to_string(),
                claude_subagent_hints: true,
                claude_fallback_model: None,
                adaptive_effort: true,
                http_max_history_messages: 20,
                http_concise_system_prompt: true,
                compact_suggest_pct: 75,
            },
        }
    }

    pub fn sanitized(&self) -> Self {
        let profile = match self.profile.as_str() {
            "max-savings" | "economy" => "economy".to_string(),
            "max-capability" | "precision" => "precision".to_string(),
            "performance" | "balanced" | "manual" | "custom" => self.profile.clone(),
            _ => "balanced".to_string(),
        };
        let enabled = if profile == "manual" {
            false
        } else {
            self.enabled
        };

        let cleaned_hint: String = self
            .antigravity_model_hint
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(120)
            .collect();
        let antigravity_model_hint = if cleaned_hint.is_empty() {
            "orchestrator".to_string()
        } else {
            cleaned_hint
        };

        let claude_fallback_model = sanitize_model_flag(self.claude_fallback_model.as_deref());

        Self {
            enabled,
            profile,
            antigravity_prefer_orchestrator: self.antigravity_prefer_orchestrator,
            antigravity_model_hint,
            claude_subagent_hints: self.claude_subagent_hints,
            claude_fallback_model,
            adaptive_effort: self.adaptive_effort,
            http_max_history_messages: self.http_max_history_messages.min(200),
            http_concise_system_prompt: self.http_concise_system_prompt,
            compact_suggest_pct: self.compact_suggest_pct.clamp(50, 95),
        }
    }
}

pub fn sanitize_model_flag(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || trimmed.starts_with('-')
        || trimmed.eq_ignore_ascii_case("default")
        || trimmed.eq_ignore_ascii_case("none")
    {
        return None;
    }
    if trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        Some(trimmed.to_string())
    } else {
        None
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClaudeTurnWorkflowOptions {
    pub effort: Option<String>,
    pub append_system_prompt: Option<String>,
    pub fallback_model: Option<String>,
}

const COMPLEX_KEYWORDS: &[&str] = &[
    "architect",
    "refactor",
    "security",
    "audit",
    "root cause",
    "race condition",
    "deadlock",
    "benchmark",
    "migration",
    "review diff",
    "pull request",
    "multi-file",
    "across the codebase",
];

const CODING_VERBS: &[&str] = &[
    "implement",
    "create",
    "build",
    "write",
    "edit",
    "fix",
    "debug",
    "update",
    "add ",
    "remove ",
    "delete ",
    "test",
];

/// Deterministic O(n) prompt complexity classifier returning `"low"`, `"medium"`, or `"high"`.
pub fn classify_prompt_effort(
    prompt: &str,
    attachment_count: usize,
    profile: &str,
) -> &'static str {
    let trimmed = prompt.trim();
    let lower = trimmed.to_ascii_lowercase();

    let is_complex = trimmed.len() > 900
        || attachment_count >= 2
        || trimmed.contains("--- Attachment:")
        || COMPLEX_KEYWORDS.iter().any(|kw| lower.contains(kw));

    let is_simple = !is_complex
        && trimmed.len() <= 160
        && attachment_count == 0
        && !trimmed.contains("```")
        && !trimmed.contains('\n')
        && !CODING_VERBS.iter().any(|kw| lower.contains(kw));

    match profile {
        "performance" | "economy" | "max-savings" => {
            if is_complex {
                "medium"
            } else {
                "low"
            }
        }
        "precision" | "max-capability" => {
            if is_simple {
                "medium"
            } else {
                "high"
            }
        }
        _ => {
            if is_complex {
                "high"
            } else if is_simple {
                "low"
            } else {
                "medium"
            }
        }
    }
}

pub fn resolve_claude_turn_options(
    prompt: &str,
    attachment_count: usize,
    explicit_model: Option<&str>,
    explicit_effort: Option<&str>,
    cfg: &AgentWorkflowConfig,
) -> ClaudeTurnWorkflowOptions {
    let explicit_eff = explicit_effort
        .map(str::trim)
        .filter(|e| !e.is_empty() && *e != "default")
        .map(ToString::to_string);

    let safe = cfg.sanitized();
    if prompt.trim_start().starts_with('/') || !safe.enabled {
        return ClaudeTurnWorkflowOptions {
            effort: explicit_eff,
            append_system_prompt: None,
            fallback_model: None,
        };
    }

    let effort = explicit_eff.or_else(|| {
        safe.adaptive_effort
            .then(|| classify_prompt_effort(prompt, attachment_count, &safe.profile).to_string())
    });
    let append_system_prompt = safe.claude_subagent_hints.then(|| {
        if safe.profile == "performance" {
            CLAUDE_PARALLEL_SUBAGENT_SYSTEM_HINT.to_string()
        } else {
            CLAUDE_SUBAGENT_SYSTEM_HINT.to_string()
        }
    });
    let normalized_model = explicit_model
        .map(str::trim)
        .filter(|m| !m.is_empty() && *m != "default");
    let fallback_model = safe
        .claude_fallback_model
        .filter(|fb| normalized_model != Some(fb.as_str()));

    ClaudeTurnWorkflowOptions {
        effort,
        append_system_prompt,
        fallback_model,
    }
}

pub fn resolve_codex_turn_effort(
    prompt: &str,
    attachment_count: usize,
    explicit_effort: Option<&str>,
    model_id: Option<&str>,
    events: &[AgentEvent],
    cfg: &AgentWorkflowConfig,
) -> Option<String> {
    if let Some(eff) = explicit_effort
        .map(str::trim)
        .filter(|e| !e.is_empty() && *e != "default")
    {
        return Some(eff.to_string());
    }

    if !cfg.enabled || !cfg.adaptive_effort || prompt.trim_start().starts_with('/') {
        return None;
    }

    let models = events
        .iter()
        .rev()
        .find(|e| e.method == "codex/models")
        .and_then(|e| e.payload.get("models"))
        .and_then(|v| v.as_array())?;

    let picked_id = model_id
        .map(str::trim)
        .filter(|m| !m.is_empty() && *m != "default");

    let target_model = match picked_id {
        Some(id) => models
            .iter()
            .find(|m| m.get("id").and_then(|v| v.as_str()) == Some(id)),
        None => models
            .iter()
            .find(|m| m.get("isDefault").and_then(|v| v.as_bool()) == Some(true))
            .or_else(|| models.first()),
    }?;

    let efforts: Vec<&str> = target_model
        .get("efforts")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();
    if efforts.is_empty() {
        return None;
    }

    let safe = cfg.sanitized();
    let desired = classify_prompt_effort(prompt, attachment_count, &safe.profile);
    if efforts.contains(&desired) {
        return Some(desired.to_string());
    }

    ["medium", "low", "high"]
        .into_iter()
        .find(|fallback| efforts.contains(fallback))
        .map(ToString::to_string)
}

pub fn pick_antigravity_orchestrator_model(
    events: &[AgentEvent],
    cfg: &AgentWorkflowConfig,
) -> Option<String> {
    if !cfg.enabled || !cfg.antigravity_prefer_orchestrator {
        return None;
    }
    let safe = cfg.sanitized();
    let hint_lower = safe.antigravity_model_hint.to_ascii_lowercase();

    let payload = &events
        .iter()
        .rev()
        .find(|e| e.method == "acp/models")?
        .payload;
    let current_id = payload.get("currentModelId").and_then(|v| v.as_str());
    let models = payload.get("availableModels").and_then(|v| v.as_array())?;

    let matched_id = models.iter().find_map(|m| {
        let model_id = m
            .get("modelId")
            .or_else(|| m.get("id"))
            .and_then(|v| v.as_str())?;
        let name = m.get("name").and_then(|v| v.as_str()).unwrap_or("");
        if model_id.to_ascii_lowercase().contains(&hint_lower)
            || name.to_ascii_lowercase().contains(&hint_lower)
        {
            Some(model_id.to_string())
        } else {
            None
        }
    })?;

    if current_id == Some(matched_id.as_str()) {
        None
    } else {
        Some(matched_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn default_workflow_enables_all_safe_optimizations() {
        let cfg = AgentWorkflowConfig::default();
        assert!(cfg.enabled);
        assert_eq!(cfg.profile, "balanced");
        assert!(cfg.antigravity_prefer_orchestrator);
        assert_eq!(cfg.antigravity_model_hint, "orchestrator");
        assert!(cfg.claude_subagent_hints);
        assert!(cfg.claude_fallback_model.is_none());
        assert!(cfg.adaptive_effort);
        assert_eq!(cfg.http_max_history_messages, 20);
        assert!(cfg.http_concise_system_prompt);
        assert_eq!(cfg.compact_suggest_pct, 75);
    }

    #[test]
    fn sanitization_clamps_bounds_and_rejects_flag_injection() {
        let dirty = AgentWorkflowConfig {
            enabled: true,
            profile: "unknown-mode".into(),
            antigravity_prefer_orchestrator: true,
            antigravity_model_hint: "  \n\t  ".into(),
            claude_subagent_hints: true,
            claude_fallback_model: Some("--dangerously-skip-permissions".into()),
            adaptive_effort: true,
            http_max_history_messages: 9999,
            http_concise_system_prompt: true,
            compact_suggest_pct: 10,
        };
        let clean = dirty.sanitized();
        assert_eq!(clean.profile, "balanced");
        assert_eq!(clean.antigravity_model_hint, "orchestrator");
        assert!(clean.claude_fallback_model.is_none());
        assert_eq!(clean.http_max_history_messages, 200);
        assert_eq!(clean.compact_suggest_pct, 50);

        let valid_fb = AgentWorkflowConfig {
            claude_fallback_model: Some("sonnet".into()),
            ..AgentWorkflowConfig::default()
        }
        .sanitized();
        assert_eq!(valid_fb.claude_fallback_model.as_deref(), Some("sonnet"));
    }

    #[test]
    fn classifier_maps_complexity_across_profiles() {
        let simple = "What does Cargo.lock do?";
        let medium = "Update src/App.vue to debounce resize events cleanly.";
        let complex = "Please audit and refactor the authentication flow across the codebase for race condition risks.";

        assert_eq!(classify_prompt_effort(simple, 0, "balanced"), "low");
        assert_eq!(classify_prompt_effort(medium, 0, "balanced"), "medium");
        assert_eq!(classify_prompt_effort(complex, 0, "balanced"), "high");

        assert_eq!(classify_prompt_effort(simple, 0, "economy"), "low");
        assert_eq!(classify_prompt_effort(medium, 0, "economy"), "low");
        assert_eq!(classify_prompt_effort(complex, 0, "economy"), "medium");

        assert_eq!(classify_prompt_effort(simple, 0, "performance"), "low");
        assert_eq!(classify_prompt_effort(complex, 0, "performance"), "medium");

        assert_eq!(classify_prompt_effort(simple, 0, "precision"), "medium");
        assert_eq!(classify_prompt_effort(medium, 0, "precision"), "high");

        // Legacy profile names remain supported cleanly.
        assert_eq!(classify_prompt_effort(medium, 0, "max-savings"), "low");
        assert_eq!(
            classify_prompt_effort(simple, 0, "max-capability"),
            "medium"
        );
        assert_eq!(classify_prompt_effort("short", 2, "balanced"), "high");

        assert_eq!(
            AgentWorkflowConfig::preset("max-savings")
                .sanitized()
                .profile,
            "economy"
        );
        assert_eq!(
            AgentWorkflowConfig::preset("max-capability")
                .sanitized()
                .profile,
            "precision"
        );
        let manual = AgentWorkflowConfig::preset("manual").sanitized();
        assert_eq!(manual.profile, "manual");
        assert!(!manual.enabled);
    }

    #[test]
    fn claude_resolution_bypasses_slash_commands_and_avoids_self_fallback() {
        let cfg = AgentWorkflowConfig {
            claude_fallback_model: Some("sonnet".into()),
            ..AgentWorkflowConfig::default()
        };

        let slash = resolve_claude_turn_options("/compact", 0, None, None, &cfg);
        assert!(slash.effort.is_none());
        assert!(slash.append_system_prompt.is_none());
        assert!(slash.fallback_model.is_none());

        let normal = resolve_claude_turn_options("What is this file?", 0, Some("opus"), None, &cfg);
        assert_eq!(normal.effort.as_deref(), Some("low"));
        assert_eq!(
            normal.append_system_prompt.as_deref(),
            Some(CLAUDE_SUBAGENT_SYSTEM_HINT)
        );
        assert_eq!(normal.fallback_model.as_deref(), Some("sonnet"));

        let same_model = resolve_claude_turn_options(
            "Refactor auth across the codebase",
            0,
            Some("sonnet"),
            Some("max"),
            &cfg,
        );
        assert_eq!(same_model.effort.as_deref(), Some("max"));
        assert!(same_model.fallback_model.is_none());
    }

    #[test]
    fn codex_effort_intersects_supported_model_efforts() {
        let cfg = AgentWorkflowConfig::default();
        assert!(resolve_codex_turn_effort("hi", 0, None, None, &[], &cfg).is_none());

        let events = vec![AgentEvent {
            sequence: 1,
            method: "codex/models".into(),
            payload: json!({
                "models": [
                    { "id": "gpt-fast", "isDefault": true, "efforts": ["low", "medium", "high"] },
                    { "id": "gpt-deep", "isDefault": false, "efforts": ["high"] }
                ]
            }),
        }];

        assert_eq!(
            resolve_codex_turn_effort("What is this?", 0, None, None, &events, &cfg).as_deref(),
            Some("low")
        );
        assert_eq!(
            resolve_codex_turn_effort("What is this?", 0, None, Some("gpt-deep"), &events, &cfg)
                .as_deref(),
            Some("high")
        );
        assert_eq!(
            resolve_codex_turn_effort("hi", 0, Some("xhigh"), None, &events, &cfg).as_deref(),
            Some("xhigh")
        );
    }

    #[test]
    fn antigravity_picks_orchestrator_when_available_and_not_already_active() {
        let cfg = AgentWorkflowConfig::default();
        let events = vec![AgentEvent {
            sequence: 1,
            method: "acp/models".into(),
            payload: json!({
                "currentModelId": "gemini-4-neon-high",
                "availableModels": [
                    { "modelId": "gemini-4-neon-high", "name": "Gemini 4 Neon (High)" },
                    { "modelId": "gemini-pro-orchestrator-carbon", "name": "Orchestrator (Carbon)" }
                ]
            }),
        }];

        assert_eq!(
            pick_antigravity_orchestrator_model(&events, &cfg).as_deref(),
            Some("gemini-pro-orchestrator-carbon")
        );

        let already_selected = vec![AgentEvent {
            sequence: 2,
            method: "acp/models".into(),
            payload: json!({
                "currentModelId": "gemini-pro-orchestrator-carbon",
                "availableModels": [
                    { "modelId": "gemini-pro-orchestrator-carbon", "name": "Orchestrator (Carbon)" }
                ]
            }),
        }];
        assert!(pick_antigravity_orchestrator_model(&already_selected, &cfg).is_none());
    }
}
