import type { AgentWorkflowConfig, AgentWorkflowProfile } from '../ipc/types';

export type CanonicalExecutionStrategyId =
  | 'performance'
  | 'balanced'
  | 'economy'
  | 'precision'
  | 'manual';

export interface ExecutionStrategyOption {
  id: CanonicalExecutionStrategyId;
  label: string;
  shortLabel: string;
  description: string;
}

export const EXECUTION_STRATEGIES: readonly ExecutionStrategyOption[] = [
  {
    id: 'performance',
    label: 'Performance',
    shortLabel: 'Performance',
    description: 'Prioritize speed and parallel execution.',
  },
  {
    id: 'balanced',
    label: 'Balanced · Default',
    shortLabel: 'Balanced',
    description: 'Optimize model selection, context and task delegation.',
  },
  {
    id: 'economy',
    label: 'Economy',
    shortLabel: 'Economy',
    description: 'Minimize token consumption and subscription usage.',
  },
  {
    id: 'precision',
    label: 'Precision',
    shortLabel: 'Precision',
    description: 'Prioritize reasoning, validation and code quality.',
  },
  {
    id: 'manual',
    label: 'Manual',
    shortLabel: 'Manual',
    description: 'Disable automatic model routing and delegation.',
  },
];

function canonicalProfile(rawProfile: string | undefined): AgentWorkflowConfig['profile'] {
  switch (rawProfile) {
    case 'max-savings':
    case 'economy':
      return 'economy';
    case 'max-capability':
    case 'precision':
      return 'precision';
    case 'performance':
    case 'balanced':
    case 'manual':
    case 'custom':
      return rawProfile;
    default:
      return 'balanced';
  }
}

export function workflowPreset(profile: AgentWorkflowProfile): AgentWorkflowConfig {
  switch (canonicalProfile(profile)) {
    case 'performance':
      return {
        enabled: true,
        profile: 'performance',
        antigravityPreferOrchestrator: true,
        antigravityModelHint: 'flash',
        claudeSubagentHints: true,
        claudeFallbackModel: null,
        adaptiveEffort: true,
        httpMaxHistoryMessages: 16,
        httpConciseSystemPrompt: true,
        compactSuggestPct: 70,
      };
    case 'economy':
      return {
        enabled: true,
        profile: 'economy',
        antigravityPreferOrchestrator: true,
        antigravityModelHint: 'orchestrator',
        claudeSubagentHints: true,
        claudeFallbackModel: null,
        adaptiveEffort: true,
        httpMaxHistoryMessages: 12,
        httpConciseSystemPrompt: true,
        compactSuggestPct: 60,
      };
    case 'precision':
      return {
        enabled: true,
        profile: 'precision',
        antigravityPreferOrchestrator: true,
        antigravityModelHint: 'orchestrator',
        claudeSubagentHints: true,
        claudeFallbackModel: null,
        adaptiveEffort: true,
        httpMaxHistoryMessages: 40,
        httpConciseSystemPrompt: true,
        compactSuggestPct: 85,
      };
    case 'manual':
      return {
        enabled: false,
        profile: 'manual',
        antigravityPreferOrchestrator: false,
        antigravityModelHint: 'orchestrator',
        claudeSubagentHints: false,
        claudeFallbackModel: null,
        adaptiveEffort: false,
        httpMaxHistoryMessages: 0,
        httpConciseSystemPrompt: false,
        compactSuggestPct: 85,
      };
    case 'custom':
      return {
        enabled: true,
        profile: 'custom',
        antigravityPreferOrchestrator: true,
        antigravityModelHint: 'orchestrator',
        claudeSubagentHints: true,
        claudeFallbackModel: null,
        adaptiveEffort: true,
        httpMaxHistoryMessages: 20,
        httpConciseSystemPrompt: true,
        compactSuggestPct: 75,
      };
    case 'balanced':
    default:
      return {
        enabled: true,
        profile: 'balanced',
        antigravityPreferOrchestrator: true,
        antigravityModelHint: 'orchestrator',
        claudeSubagentHints: true,
        claudeFallbackModel: null,
        adaptiveEffort: true,
        httpMaxHistoryMessages: 20,
        httpConciseSystemPrompt: true,
        compactSuggestPct: 75,
      };
  }
}

export const DEFAULT_AGENT_WORKFLOW_CONFIG: AgentWorkflowConfig = workflowPreset('balanced');

export function sanitizeModelFlag(raw: string | null | undefined): string | null {
  if (typeof raw !== 'string') return null;
  const trimmed = raw.trim();
  if (
    !trimmed ||
    trimmed.length > 64 ||
    trimmed.startsWith('-') ||
    trimmed.toLowerCase() === 'default' ||
    trimmed.toLowerCase() === 'none'
  ) {
    return null;
  }
  return /^[A-Za-z0-9._-]+$/.test(trimmed) ? trimmed : null;
}

export function normalizeAgentWorkflowConfig(
  raw?: Partial<AgentWorkflowConfig> | null,
): AgentWorkflowConfig {
  const base = DEFAULT_AGENT_WORKFLOW_CONFIG;
  if (!raw || typeof raw !== 'object') {
    return { ...base };
  }
  const profile = canonicalProfile(raw.profile);
  const enabled =
    profile === 'manual' ? false : typeof raw.enabled === 'boolean' ? raw.enabled : base.enabled;

  const cleanedHint = Array.from(
    (typeof raw.antigravityModelHint === 'string' ? raw.antigravityModelHint : '').trim(),
  )
    .filter((ch) => {
      const code = ch.charCodeAt(0);
      return code >= 0x20 && code !== 0x7f;
    })
    .join('')
    .slice(0, 120);

  const maxHistRaw = Number(raw.httpMaxHistoryMessages);
  const httpMaxHistoryMessages = Number.isFinite(maxHistRaw)
    ? Math.max(0, Math.min(200, Math.round(maxHistRaw)))
    : base.httpMaxHistoryMessages;

  const compactRaw = Number(raw.compactSuggestPct);
  const compactSuggestPct = Number.isFinite(compactRaw)
    ? Math.max(50, Math.min(95, Math.round(compactRaw)))
    : base.compactSuggestPct;

  return {
    enabled,
    profile,
    antigravityPreferOrchestrator:
      typeof raw.antigravityPreferOrchestrator === 'boolean'
        ? raw.antigravityPreferOrchestrator
        : base.antigravityPreferOrchestrator,
    antigravityModelHint: cleanedHint || base.antigravityModelHint,
    claudeSubagentHints:
      typeof raw.claudeSubagentHints === 'boolean'
        ? raw.claudeSubagentHints
        : base.claudeSubagentHints,
    claudeFallbackModel: sanitizeModelFlag(raw.claudeFallbackModel),
    adaptiveEffort:
      typeof raw.adaptiveEffort === 'boolean' ? raw.adaptiveEffort : base.adaptiveEffort,
    httpMaxHistoryMessages,
    httpConciseSystemPrompt:
      typeof raw.httpConciseSystemPrompt === 'boolean'
        ? raw.httpConciseSystemPrompt
        : base.httpConciseSystemPrompt,
    compactSuggestPct,
  };
}

export function activeExecutionStrategyLabel(cfg: AgentWorkflowConfig): string {
  if (!cfg.enabled || cfg.profile === 'manual') return 'Manual';
  if (cfg.profile === 'custom') return 'Custom';
  const match = EXECUTION_STRATEGIES.find((s) => s.id === canonicalProfile(cfg.profile));
  return match ? match.shortLabel : 'Balanced';
}

export function describeProviderStrategySupport(provider: string | null | undefined): string {
  switch (provider) {
    case 'antigravity':
      return 'Antigravity applies model routing, orchestrator selection and /compact hints within your ACP session.';
    case 'claude-terminal':
      return 'Claude Code applies adaptive reasoning effort, parallel subagent exploration hints and /compact thresholds.';
    case 'codex':
      return 'Codex adjusts adaptive reasoning effort (intersected with your selected model capabilities).';
    case 'local':
      return 'Ollama applies sliding history windowing and concise system prompts locally.';
    case 'openrouter':
    case 'openai-api':
    case 'anthropic-api':
      return 'Metered API providers apply bounded history windows and concise prompts to reduce per-turn token usage.';
    default:
      return 'Available optimizations adapt automatically to each provider’s native capabilities.';
  }
}

const COMPLEX_KEYWORDS = [
  'architect',
  'refactor',
  'security',
  'audit',
  'root cause',
  'race condition',
  'deadlock',
  'benchmark',
  'migration',
  'review diff',
  'pull request',
  'multi-file',
  'across the codebase',
];

const CODING_VERBS = [
  'implement',
  'create',
  'build',
  'write',
  'edit',
  'fix',
  'debug',
  'update',
  'add ',
  'remove ',
  'delete ',
  'test',
];

export function classifyPromptEffort(
  prompt: string,
  attachmentCount: number,
  profile: AgentWorkflowProfile,
): 'low' | 'medium' | 'high' {
  const trimmed = prompt.trim();
  const lower = trimmed.toLowerCase();

  const isComplex =
    trimmed.length > 900 ||
    attachmentCount >= 2 ||
    trimmed.includes('--- Attachment:') ||
    COMPLEX_KEYWORDS.some((kw) => lower.includes(kw));

  const isSimple =
    !isComplex &&
    trimmed.length <= 160 &&
    attachmentCount === 0 &&
    !trimmed.includes('```') &&
    !trimmed.includes('\n') &&
    !CODING_VERBS.some((kw) => lower.includes(kw));

  const normalized = canonicalProfile(profile);
  if (normalized === 'economy' || normalized === 'performance') {
    return isComplex ? 'medium' : 'low';
  }
  if (normalized === 'precision') {
    return isSimple ? 'medium' : 'high';
  }
  if (isComplex) return 'high';
  if (isSimple) return 'low';
  return 'medium';
}

export function findPreferredAntigravityModel<T extends { modelId: string; name: string }>(
  availableModels: T[],
  cfg: AgentWorkflowConfig,
): T | null {
  if (!cfg.enabled || !cfg.antigravityPreferOrchestrator) return null;
  const hint = (cfg.antigravityModelHint || 'orchestrator').trim().toLowerCase();
  if (!hint) return null;
  return (
    availableModels.find(
      (m) => m.modelId.toLowerCase().includes(hint) || m.name.toLowerCase().includes(hint),
    ) ?? null
  );
}
