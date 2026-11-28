import type {
  SpeckitAction,
  SpecSummary,
  SpeckitDiscovery,
  SpeckitFeaturePreview,
  SpeckitImportPreview,
  SpeckitVerdict,
} from '../ipc/types';

/** Shown next to ids matched by a non-native default pattern. */
export const CONVENTION_NOTE = 'unverified convention; not stated in official docs';

export const VERDICT_LABEL: Record<SpeckitVerdict, string> = {
  supported: 'Supported',
  partial: 'Partial',
  unsupported: 'Unsupported',
};

/** Source label for the Specs list (`null` for native specs). */
export function specSourceLabel(s: Pick<SpecSummary, 'sourceKind'>): string | null {
  return s.sourceKind === 'speckit' ? 'Spec Kit' : null;
}

export function cliLabel(cli: SpeckitDiscovery['cli']): string {
  switch (cli.status) {
    case 'not_installed':
      return 'Spec Kit CLI: not installed';
    case 'ok':
      return `Spec Kit CLI: ${cli.output ?? 'installed'}`;
    case 'timeout':
      return 'Spec Kit CLI: `specify --version` timed out';
    default:
      return `Spec Kit CLI: \`specify --version\` failed${cli.output ? ` (${cli.output})` : ''}`;
  }
}

/** Features that can be imported (spec.md present), the active one first. */
export function importableFeatures(d: SpeckitDiscovery): string[] {
  return d.features
    .filter((f) => f.verdict === 'supported')
    .sort((a, b) => Number(b.active) - Number(a.active))
    .map((f) => f.relDir);
}

/** relPath -> sha256 of every readable file in the chosen previews. */
export function expectedHashes(p: SpeckitImportPreview, chosen: readonly string[]): Record<string, string> {
  const out: Record<string, string> = {};
  for (const f of p.features) {
    if (!chosen.includes(f.relDir)) continue;
    for (const file of f.files) if (file.sha256) out[file.relPath] = file.sha256;
  }
  return out;
}

/** "FR- 2 · T 3" for the patterns that matched something. */
export function countsText(f: SpeckitFeaturePreview): string {
  const parts = f.counts.filter((c) => c.count > 0).map((c) => `${c.prefix} ${c.count}`);
  return parts.length ? parts.join(' · ') : 'No ids found';
}

/** Whether any matched pattern is an unverified convention. */
export function usesConvention(f: SpeckitFeaturePreview): boolean {
  return f.counts.some((c) => c.count > 0 && c.origin === 'convention');
}

/** Chosen features that the preview says can be imported and would change something. */
export function importTargets(p: SpeckitImportPreview | null, chosen: readonly string[]): string[] {
  if (!p) return [];
  return p.features.filter((f) => chosen.includes(f.relDir) && f.importable && f.status !== 'unchanged').map((f) => f.relDir);
}

export function previewStatusLabel(f: SpeckitFeaturePreview): string {
  if (!f.importable) return 'Cannot import';
  if (f.status === 'new') return 'New';
  if (f.status === 'unchanged') return 'Already imported';
  return 'Changed: re-import';
}

// SC-13: optional CLI actions and agent-side commands.

export const SPECKIT_INSTALL_HINT = 'Install Spec Kit yourself (`uv tool install specify-cli`); nostd never installs it';

/**
 * `^[a-z0-9-]{1,32}$` without a leading `-` (so a key is never read as an
 * option such as `--force`), as the backend checks.
 */
export function validIntegrationKey(key: string): boolean {
  return /^[a-z0-9-]{1,32}$/.test(key) && !key.startsWith('-');
}

export type SpeckitActionKind = SpeckitAction['kind'];

export const SPECKIT_ACTION_LABEL: Record<SpeckitActionKind, string> = {
  init_here: 'Init in this repository',
  integration_upgrade: 'Upgrade integration',
  integration_status: 'Integration status',
};

/** The action to preview, or null when the integration key is invalid. */
export function buildSpeckitAction(kind: SpeckitActionKind, integration: string): SpeckitAction | null {
  if (kind === 'integration_status') return { kind };
  const key = integration.trim();
  return validIntegrationKey(key) ? { kind, integration: key } : null;
}

/** Documented Spec Kit agent commands (agent-side slash commands, never shell). */
export const SPECKIT_COMMANDS = [
  'constitution',
  'specify',
  'clarify',
  'plan',
  'checklist',
  'tasks',
  'analyze',
  'implement',
  'converge',
] as const;
export type SpeckitCommand = (typeof SPECKIT_COMMANDS)[number];

/** `.` = `/speckit.plan`, `-` = `/speckit-plan` (spelling differs by integration). */
export type SpeckitSpelling = '.' | '-';

/** The composer text: `/speckit.<cmd> <args>` (one line; args trimmed). */
export function speckitCommandText(cmd: SpeckitCommand, args: string, spelling: SpeckitSpelling = '.'): string {
  const a = args.replace(/\s+/g, ' ').trim();
  return `/speckit${spelling}${cmd}${a ? ` ${a}` : ''}`;
}
