import { derived, writable } from 'svelte/store';

export type Theme = 'dark' | 'light' | 'system';
export type ResolvedTheme = 'dark' | 'light';

export const THEMES: Theme[] = ['dark', 'light', 'system'];

export function resolveTheme(theme: Theme, prefersDark: boolean): ResolvedTheme {
  if (theme === 'system') return prefersDark ? 'dark' : 'light';
  return theme;
}

/** Apply the resolved theme to the document root (data-theme attribute drives tokens.css). */
export function applyTheme(doc: Document, theme: Theme, prefersDark: boolean): ResolvedTheme {
  const resolved = resolveTheme(theme, prefersDark);
  doc.documentElement.setAttribute('data-theme', resolved);
  doc.documentElement.style.colorScheme = resolved;
  return resolved;
}

export function systemPrefersDark(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return true;
  try {
    return window.matchMedia('(prefers-color-scheme: dark)').matches;
  } catch {
    return true;
  }
}

export const theme = writable<Theme>('light');
export const prefersDark = writable<boolean>(true);
export const resolvedTheme = derived([theme, prefersDark], ([$theme, $prefersDark]) => resolveTheme($theme, $prefersDark));

export function setTheme(next: Theme) {
  theme.set(next);
  try {
    localStorage.setItem('hiveroute.theme', next);
  } catch {
    /* storage may be unavailable */
  }
}

export function loadTheme(): Theme {
  try {
    const saved = localStorage.getItem('hiveroute.theme');
    if (saved === 'dark' || saved === 'light' || saved === 'system') return saved;
  } catch {
    /* ignore */
  }
  return 'light';
}
