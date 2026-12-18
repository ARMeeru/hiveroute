import type { Locale } from './i18n';
import { t } from './i18n';

export interface RouterPreviewInput {
  tier: string;
  filesCount: number;
  testsPresent: boolean;
  weeklyRemainingPct: number;
  estLowPct: number;
  estHighPct: number;
}

/** One-line composer explanation, e.g. "medium · 2 files, tests present · weekly 61% · est ~3–5%". */
export function formatRouterPreview(locale: Locale, p: RouterPreviewInput): string {
  const files = p.filesCount === 1 ? t(locale, 'filesOne', { n: 1 }) : t(locale, 'filesMany', { n: p.filesCount });
  const tests = p.testsPresent ? t(locale, 'testsPresent') : t(locale, 'testsNone');
  return t(locale, 'routerPreviewLine', {
    tier: p.tier,
    files,
    tests,
    weekly: Math.round(p.weeklyRemainingPct),
    low: formatPct(p.estLowPct),
    high: formatPct(p.estHighPct),
  });
}

export function formatPct(value: number): string {
  if (!Number.isFinite(value)) return '—';
  const rounded = Math.round(value * 10) / 10;
  return Number.isInteger(rounded) ? String(rounded) : rounded.toFixed(1);
}

export function formatRange(low: number, high: number): string {
  return `${formatPct(low)}–${formatPct(high)}%`;
}

export function formatDuration(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return '—';
  const totalSeconds = Math.floor(ms / 1000);
  const m = Math.floor(totalSeconds / 60);
  const s = totalSeconds % 60;
  if (m >= 60) {
    const h = Math.floor(m / 60);
    return `${h}h ${m % 60}m`;
  }
  return `${m}m ${String(s).padStart(2, '0')}s`;
}

export function formatTokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}k`;
  return String(n);
}

export function formatResetIn(resetsAtMs: number | null | undefined, nowMs: number): string {
  if (!resetsAtMs) return '';
  const diff = resetsAtMs - nowMs;
  if (diff <= 0) return 'now';
  const mins = Math.floor(diff / 60000);
  const days = Math.floor(mins / 1440);
  const hours = Math.floor((mins % 1440) / 60);
  const remMins = mins % 60;
  if (days > 0) return `${days}d ${hours}h`;
  if (hours > 0) return `${hours}h ${remMins}m`;
  return `${remMins}m`;
}

export type LimitTone = 'ok' | 'warn' | 'critical';

export function limitTone(remainingPct: number): LimitTone {
  if (remainingPct < 10) return 'critical';
  if (remainingPct < 30) return 'warn';
  return 'ok';
}

/** Estimate the cost band of a composer task for the preview line. */
export function estimateTaskPreview(input: {
  goal: string;
  mode: 'cost' | 'balanced' | 'quality';
  tier?: string;
}): { tier: string; estLowPct: number; estHighPct: number } {
  const text = input.goal.toLowerCase();
  let baseTier = 2; // medium
  if (input.mode === 'cost') baseTier -= 1;
  if (input.mode === 'quality') baseTier += 1;
  if (/(blender|bpy|photoshop|jsx|security|audit|architecture|race|concurrent|distributed)/.test(text)) baseTier = 3;
  if (/(typo|rename|format|readme|comment|docs?)/.test(text) && !/(architecture|security|race)/.test(text)) baseTier = Math.min(baseTier, 1);
  const tier = ['micro', 'low', 'medium', 'high'][Math.max(0, Math.min(3, baseTier))];
  const costs: Record<string, number> = { micro: 0.6, low: 1.5, medium: 3.0, high: 6.0 };
  const c = costs[tier];
  return { tier, estLowPct: c * 0.8, estHighPct: c * 1.6 };
}
