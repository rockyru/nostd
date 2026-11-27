import type { ResolvedRepo, TemplateLocation, TemplateRepo } from '../ipc/types';

/** Deepest folder containing every path (`/`-separated), or null if none in common. */
export function commonParent(paths: string[]): string | null {
  if (!paths.length) return null;
  const split = paths.map((p) => p.replace(/\/+$/, '').split('/'));
  // A single repository: suggest the folder that holds it.
  const first = split.length === 1 ? split[0].slice(0, -1) : split[0];
  let n = first.length;
  for (const parts of split.slice(1)) {
    let i = 0;
    while (i < n && i < parts.length && parts[i] === first[i]) i++;
    n = i;
  }
  const joined = first.slice(0, n).join('/');
  return joined || (n > 0 ? '/' : null);
}

export interface ImportSummary {
  found: number;
  missing: number;
  /** "web → docs" for every dependency that will be dropped because its target is not found. */
  droppedDependencies: string[];
}

export function importSummary(repos: ResolvedRepo[]): ImportSummary {
  const byId = new Map(repos.map((r) => [r.id, r]));
  const found = repos.filter((r) => r.status === 'found');
  const dropped: string[] = [];
  for (const r of found) {
    for (const d of r.dependsOn) {
      const dep = byId.get(d);
      if (!dep || dep.status !== 'found') dropped.push(`${r.name} → ${dep?.name ?? d}`);
    }
  }
  return { found: found.length, missing: repos.length - found.length, droppedDependencies: dropped };
}

export function statusLabel(status: ResolvedRepo['status']): string {
  return status === 'found' ? 'Found' : status === 'missing' ? 'Missing' : 'Not a folder';
}

/** Locations to send for a template, in template order, skipping unlocated repositories. */
export function templateLocations(
  repos: TemplateRepo[],
  picked: Record<string, string | undefined>,
): TemplateLocation[] {
  return repos.flatMap((r) => (picked[r.id] ? [{ id: r.id, path: picked[r.id] as string }] : []));
}
