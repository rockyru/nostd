import { describe, expect, it } from 'vitest';
import { ANSI_KEYS, resolveTerminalTheme, xtermTheme } from '../features/terminal/terminalThemes';

function luminance(hex: string): number {
  const n = hex.replace('#', '');
  const [r, g, b] = [0, 2, 4].map((i) => {
    const c = parseInt(n.slice(i, i + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

describe('terminal themes', () => {
  it('defines every ANSI colour for both themes', () => {
    for (const mode of ['dark', 'light'] as const) {
      const theme = xtermTheme(mode);
      for (const key of ANSI_KEYS) expect(theme[key], `${mode}.${key}`).toMatch(/^#[0-9a-f]{6}$/);
    }
  });

  it('keeps light-theme text readable on the light background (WCAG AA 4.5:1)', () => {
    const light = xtermTheme('light');
    const bg = light.background as string;
    expect(contrast(light.foreground as string, bg)).toBeGreaterThanOrEqual(4.5);
    for (const key of ANSI_KEYS) {
      expect(contrast(light[key] as string, bg), key).toBeGreaterThanOrEqual(4.5);
    }
  });

  it('keeps dark-theme colours readable on the dark background (except black)', () => {
    const dark = xtermTheme('dark');
    for (const key of ANSI_KEYS.filter((k) => k !== 'black' && k !== 'brightBlack')) {
      expect(contrast(dark[key] as string, dark.background as string), key).toBeGreaterThanOrEqual(4.5);
    }
  });

  it('follows the app theme unless forced', () => {
    expect(resolveTerminalTheme('match', 'light')).toBe('light');
    expect(resolveTerminalTheme(undefined, 'dark')).toBe('dark');
    expect(resolveTerminalTheme('dark', 'light')).toBe('dark');
    expect(resolveTerminalTheme('light', 'dark')).toBe('light');
  });
});
