import { describe, expect, it, beforeEach } from 'vitest';
import { get } from 'svelte/store';
import { applyTheme, loadTheme, resolveTheme, setTheme, systemPrefersDark, theme } from './theme';
import { loadLocale, locale, setLocale, t, translator } from './i18n';

describe('theme', () => {
  beforeEach(() => {
    localStorage.clear();
    document.documentElement.removeAttribute('data-theme');
  });

  it('resolves dark, light and system themes', () => {
    expect(resolveTheme('dark', false)).toBe('dark');
    expect(resolveTheme('light', true)).toBe('light');
    expect(resolveTheme('system', true)).toBe('dark');
    expect(resolveTheme('system', false)).toBe('light');
  });

  it('applies resolved theme to the document root', () => {
    const resolved = applyTheme(document, 'system', false);
    expect(resolved).toBe('light');
    expect(document.documentElement.getAttribute('data-theme')).toBe('light');
    expect(document.documentElement.style.colorScheme).toBe('light');
    applyTheme(document, 'dark', false);
    expect(document.documentElement.getAttribute('data-theme')).toBe('dark');
  });

  it('persists theme selection and defaults to light', () => {
    expect(loadTheme()).toBe('light');
    setTheme('dark');
    expect(get(theme)).toBe('dark');
    expect(loadTheme()).toBe('dark');
    setTheme('light');
    expect(get(theme)).toBe('light');
    expect(loadTheme()).toBe('light');
    setTheme('system');
    expect(get(theme)).toBe('system');
    expect(loadTheme()).toBe('system');
    expect(typeof systemPrefersDark()).toBe('boolean');
  });

  it('ignores invalid saved themes and falls back to light', () => {
    localStorage.setItem('hiveroute.theme', 'neon');
    expect(loadTheme()).toBe('light');
    localStorage.removeItem('hiveroute.theme');
    expect(loadTheme()).toBe('light');
  });
});

describe('i18n', () => {
  beforeEach(() => {
    localStorage.clear();
    locale.set('en');
  });

  it('translates EN and RU strings with interpolation and fallback', () => {
    expect(t('en', 'run')).toBe('Run');
    expect(t('ru', 'run')).toBe('Запустить');
    expect(t('en', 'onboardingStep', { current: 2, total: 5 })).toBe('Step 2 of 5');
    expect(t('ru', 'statsCoverage', { covered: 10, total: 12, pct: 83 })).toContain('измерено на 10 из 12');
    expect(t('en', 'missing_key')).toBe('missing_key');
    expect(t('ru', 'missing_key')).toBe('missing_key');
  });

  it('updates locale store, document language and localStorage', () => {
    setLocale('ru');
    expect(get(locale)).toBe('ru');
    expect(document.documentElement.lang).toBe('ru');
    expect(get(translator)('board')).toBe('Роевая доска');
    setLocale('en');
    expect(get(locale)).toBe('en');
    expect(loadLocale()).toBe('en');
  });

  it('loads saved locale preferences', () => {
    localStorage.setItem('hiveroute.language', 'ru');
    expect(loadLocale()).toBe('ru');
    localStorage.setItem('hiveroute.language', 'fr');
    expect(loadLocale()).toBe('en');
  });
});
