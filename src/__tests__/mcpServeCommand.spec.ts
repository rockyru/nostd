import { describe, expect, it } from 'vitest';
import { mcpServeCommand, shellQuote } from '../utils/contextIndex';

describe('mcpServeCommand', () => {
  it('lists only enabled repositories, in order', () => {
    expect(
      mcpServeCommand('g1', [
        { repoId: 'r1', enabled: true },
        { repoId: 'r2', enabled: false },
        { repoId: 'r3', enabled: true },
      ]),
    ).toBe('nostd-context serve --mcp --workspace g1 --repo r1 --repo r3');
  });

  it('is null without an enabled repository', () => {
    expect(mcpServeCommand('g1', [{ repoId: 'r1', enabled: false }])).toBeNull();
    expect(mcpServeCommand('g1', [])).toBeNull();
  });

  it('quotes anything that is not a plain token', () => {
    expect(shellQuote('abc-123_x.y')).toBe('abc-123_x.y');
    expect(shellQuote("a b'c")).toBe(`'a b'\\''c'`);
    expect(shellQuote('$(rm -rf /)')).toBe("'$(rm -rf /)'");
  });
});
