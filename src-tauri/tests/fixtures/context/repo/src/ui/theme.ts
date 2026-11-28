// Theme tokens and switching (synthetic evaluation fixture).

export type ThemeName = 'dark' | 'light';

export const palettes: Record<ThemeName, Record<string, string>> = {
  dark: { background: '#101114', foreground: '#e6e6e6', accent: '#7aa2f7' },
  light: { background: '#ffffff', foreground: '#1f2328', accent: '#0969da' },
};

/** Applies a palette as CSS custom properties on the document root. */
export function applyTheme(name: ThemeName): void {
  const root = document.documentElement;
  for (const [token, value] of Object.entries(palettes[name])) {
    root.style.setProperty(`--${token}`, value);
  }
  root.dataset.theme = name;
}

export function preferredTheme(): ThemeName {
  return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
}
