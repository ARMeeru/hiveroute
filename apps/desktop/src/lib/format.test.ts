import { describe, expect, it } from 'vitest';
import { formatDuration, formatPct, formatRange, formatResetIn, formatRouterPreview, formatTokens, estimateTaskPreview, limitTone } from './format';
import { statsToCsv, statsToJson } from './export';
import { createDemoSnapshot } from '../test/fixtures';

describe('format helpers', () => {
  it('formats the composer router one-liner in EN', () => {
    const line = formatRouterPreview('en', {
      tier: 'medium',
      filesCount: 2,
      testsPresent: true,
      weeklyRemainingPct: 61,
      estLowPct: 3,
      estHighPct: 5,
    });
    expect(line).toBe('medium · 2 files · tests present · weekly 61% · est ~3–5%');
  });

  it('formats the composer router one-liner in RU and handles singular files', () => {
    const line = formatRouterPreview('ru', {
      tier: 'low',
      filesCount: 1,
      testsPresent: false,
      weeklyRemainingPct: 78.6,
      estLowPct: 1.2,
      estHighPct: 2.4,
    });
    expect(line).toContain('low · 1 файл · тесты не найдены · неделя 79% · оценка ~1.2–2.4%');
  });

  it('formats percentages, ranges, tokens and durations', () => {
    expect(formatPct(61)).toBe('61');
    expect(formatPct(1.25)).toBe('1.3');
    expect(formatPct(Number.NaN)).toBe('—');
    expect(formatRange(2.4, 4.8)).toBe('2.4–4.8%');
    expect(formatTokens(950)).toBe('950');
    expect(formatTokens(12400)).toBe('12.4k');
    expect(formatTokens(2500000)).toBe('2.5M');
    expect(formatDuration(42000)).toBe('0m 42s');
    expect(formatDuration(192000)).toBe('3m 12s');
    expect(formatDuration(7_500_000)).toBe('2h 5m');
    expect(formatDuration(-1)).toBe('—');
  });

  it('formats reset countdowns', () => {
    const now = 1_000_000;
    expect(formatResetIn(now + 2 * 3600_000 + 14 * 60_000, now)).toBe('2h 14m');
    expect(formatResetIn(now + 4 * 86400_000 + 6 * 3600_000, now)).toBe('4d 6h');
    expect(formatResetIn(now - 1, now)).toBe('now');
    expect(formatResetIn(null, now)).toBe('');
  });

  it('applies limit tone thresholds', () => {
    expect(limitTone(61)).toBe('ok');
    expect(limitTone(30)).toBe('ok');
    expect(limitTone(29.9)).toBe('warn');
    expect(limitTone(10)).toBe('warn');
    expect(limitTone(9.9)).toBe('critical');
  });

  it('estimates task tiers and cost bands deterministically', () => {
    expect(estimateTaskPreview({ goal: 'Fix typo in README', mode: 'balanced' }).tier).toBe('low');
    expect(estimateTaskPreview({ goal: 'Write a Blender bpy script for cubes', mode: 'balanced' }).tier).toBe('high');
    expect(estimateTaskPreview({ goal: 'Add page', mode: 'cost' }).tier).toBe('low');
    expect(estimateTaskPreview({ goal: 'Add page', mode: 'quality' }).tier).toBe('high');
    const bug = estimateTaskPreview({ goal: 'Implement transactional scheduler', mode: 'balanced' });
    expect(bug.estLowPct).toBeLessThan(bug.estHighPct);
    expect(bug.estLowPct).toBeCloseTo(bug.tier === 'high' ? 4.8 : 2.4);
  });

  it('exports stats as CSV with escaping and as JSON', () => {
    const snap = createDemoSnapshot(1_700_000_000_000);
    const csv = statsToCsv(snap.stats.rows);
    expect(csv.split('\n')[0]).toBe('provider,model,tier,task_type,turns,successes,success_rate,avg_cost_pct,total_cost_pct');
    expect(csv).toContain('codex,runtime-deep,medium,feature,34,31,0.9120,3.0000,102.0000');
    const escaped = statsToCsv([{ ...snap.stats.rows[0], model: 'weird,"model"' }]);
    expect(escaped).toContain('"weird,""model"""');
    const parsed = JSON.parse(statsToJson(snap.stats));
    expect(parsed.format).toBe('hiveroute-stats-v1');
    expect(parsed.rows.length).toBe(snap.stats.rows.length);
    expect(parsed.savings.savedPct).toBeCloseTo(467.5);
  });
});
