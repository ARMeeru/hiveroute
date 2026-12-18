import type { DoctorUi, RoleSetting, SettingsUi, UiSnapshot } from './types';

const DEFAULT_ROLES: Record<string, RoleSetting> = {
  planner: { provider: 'auto', model: 'auto', effort: 'medium', permissions: 'read-only' },
  explorer: { provider: 'auto', model: 'auto', effort: 'low', permissions: 'read-only' },
  reviewer: { provider: 'auto', model: 'auto', effort: 'medium', permissions: 'read-only' },
  coder: { provider: 'auto', model: 'auto', effort: 'medium', permissions: 'workspace-write' },
  tester: { provider: 'auto', model: 'auto', effort: 'low', permissions: 'workspace-write' },
  'doc-writer': { provider: 'auto', model: 'auto', effort: 'low', permissions: 'workspace-write' },
  integrator: { provider: 'auto', model: 'auto', effort: 'high', permissions: 'workspace-write' },
};

export function defaultSettings(): SettingsUi {
  return {
    theme: 'dark',
    language: 'en',
    mode: 'balanced',
    reservePct: 15,
    lowLimitPct: 30,
    criticalLimitPct: 10,
    hardStopPct: 2,
    explorationRate: 0.05,
    allowPaidApi: false,
    pinnedModel: '',
    pinnedEffort: 'auto',
    roles: { ...DEFAULT_ROLES },
    fallback: [
      { kind: 'tier', label: 'Tier medium', tier: 'medium', enabled: true },
      { kind: 'tier', label: 'Tier low', tier: 'low', enabled: true },
      { kind: 'local', label: 'Local model', enabled: true },
      { kind: 'paid_api', label: 'Paid API', enabled: false },
    ],
    securityProfile: 'workspace-write',
    networkPolicy: 'deny',
    blockSecrets: true,
    autoAllowReadOnly: false,
    sessionMinutes: 30,
    commandPolicy: { deny: [], ask: [], allow: [] },
    hooks: { preTask: '', postTurn: '', onFailure: '', onLimit: '', onSwitch: '' },
    mcpServers: [],
    notifications: true,
    tray: true,
    retentionDays: 30,
    artifactQuotaMb: 512,
  };
}

export function defaultDoctor(): DoctorUi {
  return {
    status: 'ok',
    checks: [],
    versions: { hive: '0.1.1', protocol: '', codex: '', git: '', node: '' },
    paths: { dataDir: '', dbPath: '', configPath: '', snapshots: '' },
    metrics: { routingLatencyMs: 0, queueDepth: 0, eventLagMs: 0, coreRssMb: 0, uiRssMb: 0 },
    auditOk: false,
  };
}

export function createEmptySnapshot(_now = Date.now()): UiSnapshot {
  return {
    projects: [],
    activeProjectId: '',
    threads: [],
    tasks: [],
    limits: [],
    approvals: [],
    decisions: [],
    stats: {
      rows: [],
      savings: {
        totalTurns: 0,
        turnsWithCostData: 0,
        measuredTurns: 0,
        estimatedTurns: 0,
        baselineCostPct: 0,
        actualCostPct: 0,
        savedPct: 0,
        coverageRatio: 0,
        methodology: '',
      },
      trend: [],
    },
    settings: defaultSettings(),
    doctor: defaultDoctor(),
    memory: [],
    artifacts: [],
    blackboard: [],
    notifications: [],
    views: { cards: 0 },
    providers: [],
    update: null,
  };
}

/**
 * Production UI starts from real (empty) state. Demo content lives only in
 * `src/test/fixtures.ts` and must never be imported by production code.
 */
export function createInitialSnapshot(now = Date.now()): UiSnapshot {
  return createEmptySnapshot(now);
}
