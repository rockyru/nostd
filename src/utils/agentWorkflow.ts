import type { AgentWorkflowConfig, AgentWorkflowProfile } from '../ipc/types';

export function workflowPreset(profile: AgentWorkflowProfile): AgentWorkflowConfig {
  switch (profile) {
    case 'max-savings':
      return {
        enabled: true,
        profile: 'max-savings',
        antigravityPreferOrchestrator: true,
        antigravityModelHint: 'orchestrator',
        claudeSubagentHints: true,
        claudeFallbackModel: null,
        adaptiveEffort: true,
        httpMaxHistoryMessages: 12,
        httpConciseSystemPrompt: true,
        compactSuggestPct: 60,
      };
    case 'max-capability':
      return {
        enabled: true,
        profile: 'max-capability',
        antigravityPreferOrchestrator: true,
        antigravityModelHint: 'orchestrator',
        claudeSubagentHints: true,
        claudeFallbackModel: null,
        adaptiveEffort: true,
        httpMaxHistoryMessages: 40,
        httpConciseSystemPrompt: true,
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
  const rawProfile = raw.profile;
  const profile: AgentWorkflowProfile =
    rawProfile === 'balanced' ||
    rawProfile === 'max-savings' ||
    rawProfile === 'max-capability' ||
    rawProfile === 'custom'
      ? rawProfile
      : 'balanced';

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
    enabled: typeof raw.enabled === 'boolean' ? raw.enabled : base.enabled,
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

  if (profile === 'max-savings') {
    return isComplex ? 'medium' : 'low';
  }
  if (profile === 'max-capability') {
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
