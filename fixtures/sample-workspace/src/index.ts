export interface HealthCheck {
  service: string;
  ok: boolean;
  latencyMs: number;
}

export function summarizeHealth(checks: HealthCheck[]): string {
  const failing = checks.filter((c) => !c.ok);
  return failing.length === 0
    ? `All ${checks.length} fixture checks passed.`
    : `${failing.length} fixture checks failed.`;
}
