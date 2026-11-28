import type { TaskLink } from '../ipc/types';

/** "Task TASK-0001 · SPEC-002" (the spec part only when linked). */
export function taskLinkChipLabel(link: Pick<TaskLink, 'taskKey' | 'specKey'>): string {
  return link.specKey ? `Task ${link.taskKey} · ${link.specKey}` : `Task ${link.taskKey}`;
}

/** Pull request links by URL, newest first per URL (input order kept). */
export function pullLinksByUrl(links: TaskLink[]): Map<string, TaskLink> {
  const out = new Map<string, TaskLink>();
  for (const l of links) {
    if (l.kind === 'pull_request' && !out.has(l.url)) out.set(l.url, l);
  }
  return out;
}

export function ciResultText(result: 'pass' | 'fail' | 'error', runCount: number): string {
  const runs = `${runCount} run${runCount === 1 ? '' : 's'}`;
  if (result === 'pass') return `CI passed (${runs}); recorded as evidence.`;
  if (result === 'fail') return `CI failed (${runs}); recorded as evidence.`;
  return `CI result unclear (${runs}); recorded as evidence.`;
}
