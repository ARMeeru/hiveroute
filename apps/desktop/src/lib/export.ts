import type { StatRow, StatsUi } from './types';

/** CSV export matching the Rust core's turns CSV spirit: stable header + rows. */
export function statsToCsv(rows: StatRow[]): string {
  const header = 'provider,model,tier,task_type,turns,successes,success_rate,avg_cost_pct,total_cost_pct';
  const lines = rows.map((r) =>
    [r.provider, r.model, r.tier, r.taskType, r.turns, r.successes, r.successRate.toFixed(4), r.avgCostPct.toFixed(4), r.totalCostPct.toFixed(4)]
      .map((v) => csvField(String(v)))
      .join(','),
  );
  return `${header}\n${lines.join('\n')}${lines.length ? '\n' : ''}`;
}

export function statsToJson(stats: StatsUi): string {
  return JSON.stringify(
    {
      format: 'hiveroute-stats-v1',
      savings: stats.savings,
      rows: stats.rows,
      trend: stats.trend,
    },
    null,
    2,
  );
}

function csvField(s: string): string {
  return /[",\n\r]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
}
