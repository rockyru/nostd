// Password strength rules (synthetic evaluation fixture).

export interface PasswordPolicy {
  minLength: number;
  requireDigit: boolean;
  requireSymbol: boolean;
}

export const DEFAULT_POLICY: PasswordPolicy = {
  minLength: 12,
  requireDigit: true,
  requireSymbol: true,
};

/** Returns the list of unmet password requirements. */
export function validatePassword(candidate: string, policy = DEFAULT_POLICY): string[] {
  const problems: string[] = [];
  if (candidate.length < policy.minLength) {
    problems.push(`must be at least ${policy.minLength} characters`);
  }
  if (policy.requireDigit && !/\d/.test(candidate)) {
    problems.push('must contain a digit');
  }
  if (policy.requireSymbol && !/[^A-Za-z0-9]/.test(candidate)) {
    problems.push('must contain a symbol');
  }
  return problems;
}
