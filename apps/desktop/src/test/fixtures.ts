import type {
  ApprovalItem,
  DoctorUi,
  LimitWindowUi,
  MemoryFactUi,
  ProviderCatalogEntryUi,
  RoleSetting,
  RouterDecisionItem,
  SettingsUi,
  StatsUi,
  ThreadSummary,
  UiSnapshot,
  UiTask,
} from '../lib/types';

/**
 * TEST ONLY. Rich demo snapshot used by component/bridge tests so existing
 * assertions keep exercising populated views. Production code must never
 * import this module.
 */

const DEMO_ROLES: Record<string, RoleSetting> = {
  planner: { provider: 'codex', model: 'runtime-deep', effort: 'high', permissions: 'read-only' },
  explorer: { provider: 'codex', model: 'runtime-fast', effort: 'low', permissions: 'read-only' },
  reviewer: { provider: 'codex', model: 'runtime-fast', effort: 'medium', permissions: 'read-only' },
  coder: { provider: 'codex', model: 'runtime-deep', effort: 'medium', permissions: 'workspace-write' },
  tester: { provider: 'codex', model: 'runtime-fast', effort: 'low', permissions: 'workspace-write' },
  'doc-writer': { provider: 'codex', model: 'runtime-fast', effort: 'low', permissions: 'workspace-write' },
  integrator: { provider: 'codex', model: 'runtime-deep', effort: 'high', permissions: 'workspace-write' },
};

export function demoSettings(): SettingsUi {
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
    roles: { ...DEMO_ROLES },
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
    commandPolicy: {
      deny: ['rm -rf /', 'Remove-Item -Recurse -Force C:\\Windows', 'curl … | sh'],
      ask: ['git push', 'git reset --hard', 'npm install / pip install'],
      allow: ['cargo test', 'pnpm test', 'git status', 'git diff'],
    },
    hooks: {
      preTask: 'git rev-parse --show-toplevel',
      postTurn: '',
      onFailure: 'echo "$HIVE_TASK_ID failed" >> .hive/failures.log',
      onLimit: '',
      onSwitch: '',
    },
    mcpServers: [
      { name: 'filesystem', transport: 'stdio', enabled: true, health: 'ok' },
      { name: 'github', transport: 'http', enabled: false, health: 'ok' },
    ],
    notifications: true,
    tray: true,
    retentionDays: 30,
    artifactQuotaMb: 512,
  };
}

export function demoDoctor(): DoctorUi {
  return {
    status: 'ok',
    checks: [
      { name: 'config', status: 'ok', detail: 'profile=workspace-write network=deny mode=balanced' },
      { name: 'database', status: 'ok', detail: 'schema_version=3 integrity=ok' },
      { name: 'audit_chain', status: 'ok', detail: '42 entries verified' },
      { name: 'git', status: 'ok', detail: 'git version 2.54.0.windows.1' },
      { name: 'codex_binary', status: 'ok', detail: 'version=codex-cli 0.174.0 channel=override' },
      { name: 'codex_schema_snapshot', status: 'ok', detail: 'fixtures/schemas/0.174.0 present' },
      { name: 'codex_auth', status: 'ok', detail: 'logged in (chatgpt, plan=plus)' },
      { name: 'mcp', status: 'ok', detail: '1 enabled server healthy' },
    ],
    versions: { hive: '0.1.0', protocol: '1', codex: '0.174.0', git: '2.54.0', node: '24.16.0' },
    paths: {
      dataDir: 'C:\\Users\\you\\AppData\\Local\\HiveRoute',
      dbPath: 'C:\\Users\\you\\AppData\\Local\\HiveRoute\\hiveroute.db',
      configPath: 'C:\\Users\\you\\AppData\\Local\\HiveRoute\\hive.toml',
      snapshots: 'refs/hive/snapshots/*',
    },
    metrics: { routingLatencyMs: 1.8, queueDepth: 0, eventLagMs: 42, coreRssMb: 38, uiRssMb: 96 },
    auditOk: true,
  };
}

export function demoProviders(): ProviderCatalogEntryUi[] {
  return [
    {
      id: 'codex',
      name: 'Codex',
      category: 'agent',
      description: 'Official Codex app-server and CLI.',
      docsUrl: 'https://developers.openai.com/codex',
      installUrl: 'https://developers.openai.com/codex',
      installCommand: 'npm install -g @openai/codex',
      installed: true,
      connected: true,
      modes: [
        {
          id: 'app-server',
          label: 'App server',
          transport: 'stdio',
          providerId: 'codex',
          execution: true,
          connectable: true,
          installed: true,
          authenticated: true,
          connected: true,
          loginCommand: 'codex login',
          docsUrl: 'https://developers.openai.com/codex',
        },
        {
          id: 'cli',
          label: 'Codex CLI',
          transport: 'cli',
          providerId: 'codex',
          execution: true,
          connectable: true,
          installed: true,
          authenticated: true,
          connected: false,
          loginCommand: 'codex login',
        },
        {
          id: 'wsl',
          label: 'WSL Codex',
          transport: 'cli',
          providerId: 'codex',
          execution: true,
          connectable: false,
          installed: false,
          authenticated: null,
          connected: false,
          installCommand: 'wsl -- codex',
          notes: 'Install Codex inside WSL to use it.',
        },
      ],
    },
    {
      id: 'opencode',
      name: 'OpenCode',
      category: 'agent',
      description: 'OpenCode agent CLI or OpenAI-compatible inference API.',
      docsUrl: 'https://opencode.ai/docs/',
      installUrl: 'https://opencode.ai/docs/',
      installCommand: 'npm install -g @opencode/cli',
      installed: true,
      connected: true,
      modes: [
        {
          id: 'cli',
          label: 'OpenCode CLI',
          transport: 'opencode-cli',
          providerId: 'opencode',
          execution: true,
          connectable: true,
          installed: true,
          authenticated: null,
          connected: true,
          loginCommand: 'opencode auth login',
          installCommand: 'npm install -g @opencode/cli',
          docsUrl: 'https://opencode.ai/docs/',
        },
        {
          id: 'api',
          label: 'OpenCode inference API',
          transport: 'openai-compatible',
          providerId: 'opencode-api',
          execution: true,
          connectable: true,
          installed: true,
          authenticated: false,
          connected: false,
          credentialKey: 'provider.opencode.api_key',
          baseUrl: 'https://opencode.ai/inference/openai/v1',
          docsUrl: 'https://opencode.ai/docs/',
          notes: 'OpenCode Zen/Console OpenAI-compatible inference API',
        },
      ],
    },
    {
      id: 'openai-api',
      name: 'OpenAI-compatible API',
      category: 'api',
      description: 'Paid API fallback for OpenAI-compatible endpoints.',
      docsUrl: 'https://platform.openai.com/docs',
      installed: true,
      connected: false,
      modes: [
        {
          id: 'api',
          label: 'API key',
          transport: 'http api',
          providerId: 'openai-api',
          execution: true,
          connectable: true,
          installed: true,
          authenticated: false,
          connected: false,
          credentialKey: 'OPENAI_API_KEY',
          baseUrl: 'https://api.openai.com/v1',
        },
      ],
    },
    {
      id: 'ollama',
      name: 'Ollama',
      category: 'local',
      description: 'Local models served by Ollama.',
      docsUrl: 'https://ollama.com',
      installUrl: 'https://ollama.com/download',
      installCommand: 'ollama serve',
      installed: false,
      connected: false,
      modes: [
        {
          id: 'local',
          label: 'Local server',
          transport: 'http',
          providerId: 'ollama',
          execution: true,
          connectable: true,
          installed: false,
          authenticated: null,
          connected: false,
          baseUrl: 'http://127.0.0.1:11434',
          installUrl: 'https://ollama.com/download',
        },
      ],
    },
  ];
}

function makeDecision(overrides: Partial<RouterDecisionItem> & Pick<RouterDecisionItem, 'id' | 'turnId' | 'taskId' | 'goal' | 'provider' | 'model'>): RouterDecisionItem {
  const now = Date.now();
  return {
    effort: 'medium',
    tier: 'medium',
    reason: 'tier medium for complexity 3 / feature (score 104.2, cost ~3.00%, pressure 0.02)',
    confidence: 0.86,
    estLowPct: 2.4,
    estExpectedPct: 3.0,
    estHighPct: 4.6,
    alternatives: [
      { provider: 'codex', model: 'runtime-fast', tier: 'low', score: 99.4, estCostPct: 1.5 },
      { provider: 'local', model: 'qwen2.5-coder-14b', tier: 'medium', score: 98.1, estCostPct: 0.0 },
    ],
    rules: [
      { rule: 'required_tier', detail: 'complexity=3 task_type=feature mode=Balanced deep=false escalation=0 -> medium' },
      { rule: 'limit_pressure', detail: 'tightest_remaining=61.00% weekly_remaining=Some(61.0) pressure=0.02 critical=false reserve_active=false hard_stop=false' },
    ],
    candidates: [
      { provider: 'codex', model: 'runtime-deep', tier: 'medium', eligible: true, score: 104.2 },
      { provider: 'codex', model: 'runtime-fast', tier: 'low', eligible: false, score: 99.4, rejectedReason: 'tier low below required medium' },
      { provider: 'local', model: 'qwen2.5-coder-14b', tier: 'medium', eligible: true, score: 98.1 },
      { provider: 'api', model: 'deepseek-chat', tier: 'medium', eligible: false, score: 0, rejectedReason: 'paid API not allowed' },
    ],
    limits: { pressure: 0.02, tightestRemainingPct: 61, weeklyRemainingPct: 61, reserveActive: false, critical: false, hardStop: false },
    bandit: { fired: false, reason: 'draw 0.1730 >= exploration_rate 0.0500' },
    outcome: 'success',
    wrong: false,
    createdAt: now - 120000,
    durationMs: 84200,
    ...overrides,
  };
}

export function createDemoSnapshot(now = Date.now()): UiSnapshot {
  const projectId = 'prj_hiveroute';
  const threads: ThreadSummary[] = [
    { id: 'thr_csv', projectId, title: 'Add CSV export with tests & docs', status: 'running', provider: 'codex', model: 'runtime-deep', updatedAt: now - 30000, taskCount: 5 },
    { id: 'thr_audit', projectId, title: 'Security audit of auth flow', status: 'waiting_approval', provider: 'codex', model: 'runtime-deep', updatedAt: now - 180000, taskCount: 4 },
    { id: 'thr_theme', projectId, title: 'Dark theme contrast fixes', status: 'done', provider: 'codex', model: 'runtime-fast', updatedAt: now - 1500000, taskCount: 3 },
    { id: 'thr_queue', projectId, title: 'Nightly dependency refresh', status: 'deferred', provider: 'codex', model: 'runtime-fast', updatedAt: now - 3600000, taskCount: 2 },
    { id: 'thr_broken', projectId, title: 'Parser regression on quoted commas', status: 'failed', provider: 'codex', model: 'runtime-deep', updatedAt: now - 7200000, taskCount: 3 },
  ];

  const tasks: UiTask[] = [
    {
      id: 'tsk_explore', projectId, threadId: 'thr_csv', title: 'Explore project context', prompt: 'Explore the repository for CSV export requirements', role: 'explorer',
      status: 'done', provider: 'codex', model: 'runtime-fast', effort: 'low', tier: 'low', progress: 1, currentAction: 'Completed', tokens: 4200, costPct: 0.6, elapsedMs: 42000,
      deps: [], claimedFiles: [], facts: ['CSV writer lives in src/lib/server/csv.ts', 'Tests run with `pnpm test`', 'Route handlers are under src/routes/'], startedAt: now - 360000,
    },
    {
      id: 'tsk_impl', projectId, threadId: 'thr_csv', title: 'Implement CSV export endpoint', prompt: 'Add a CSV export endpoint with streaming and tests', role: 'coder',
      status: 'running', provider: 'codex', model: 'runtime-deep', effort: 'medium', tier: 'medium', progress: 0.62, currentAction: 'Editing src/routes/export.ts', tokens: 18420, costPct: 3.2, elapsedMs: 192000,
      deps: ['tsk_explore'], claimedFiles: ['src/routes/export.ts', 'src/lib/server/csv.ts'], facts: ['Streams rows with backpressure; handles quoted commas'], startedAt: now - 200000,
    },
    {
      id: 'tsk_tests', projectId, threadId: 'thr_csv', title: 'Add CSV export tests', prompt: 'Add tests for CSV escape edge cases', role: 'tester',
      status: 'running', provider: 'codex', model: 'runtime-fast', effort: 'low', tier: 'low', progress: 0.35, currentAction: 'Writing tests/csv-export.test.ts', tokens: 6120, costPct: 1.1, elapsedMs: 87000,
      deps: ['tsk_explore'], claimedFiles: ['tests/csv-export.test.ts'], facts: ['Added edge cases for quotes and CRLF'], startedAt: now - 90000,
    },
    {
      id: 'tsk_docs', projectId, threadId: 'thr_csv', title: 'Document CSV export', prompt: 'Document CSV export usage and limits', role: 'doc-writer',
      status: 'done', provider: 'codex', model: 'runtime-fast', effort: 'low', tier: 'low', progress: 1, currentAction: 'Completed', tokens: 3100, costPct: 0.4, elapsedMs: 35000,
      deps: ['tsk_explore'], claimedFiles: ['docs/export.md'], facts: ['Documented streaming limits and query params'], startedAt: now - 120000,
    },
    {
      id: 'tsk_audit', projectId, threadId: 'thr_audit', title: 'Run security checks and push branch', prompt: 'Audit auth flow and push the hardening branch', role: 'reviewer',
      status: 'waiting_approval', provider: 'codex', model: 'runtime-deep', effort: 'high', tier: 'high', progress: 0.25, currentAction: 'Waiting for approval: git push origin main', tokens: 9820, costPct: 2.4, elapsedMs: 143000,
      deps: [], claimedFiles: [], facts: ['Token rotation path looks correct'], approvalId: 'apr_1', startedAt: now - 150000,
    },
    {
      id: 'tsk_review', projectId, threadId: 'thr_csv', title: 'Review CSV export change', prompt: 'Review the CSV export implementation and tests', role: 'reviewer',
      status: 'pending', provider: 'codex', model: 'runtime-deep', effort: 'medium', tier: 'medium', progress: 0, currentAction: 'Queued — waiting on dependencies', tokens: 0, costPct: 0, elapsedMs: 0,
      deps: ['tsk_impl', 'tsk_tests', 'tsk_docs'], claimedFiles: [], facts: [], startedAt: now,
    },
  ];

  const limits: LimitWindowUi[] = [
    { id: 'five_hour', kind: '5h', usedPct: 22, remainingPct: 78, resetsAtMs: now + (2 * 60 + 14) * 60000 },
    { id: 'weekly', kind: 'weekly', usedPct: 39, remainingPct: 61, resetsAtMs: now + (4 * 24 + 6) * 3600000 },
  ];

  const approvals: ApprovalItem[] = [
    {
      id: 'apr_1', taskId: 'tsk_audit', kind: 'command', risk: 'network', summary: 'Run command: git push origin main', command: 'git push origin main', cwd: 'C:\\ProjectC\\HiveRoute',
      details: '{\n  "command": "git push origin main",\n  "cwd": "C:\\\\ProjectC\\\\HiveRoute",\n  "reason": "Publish the security hardening branch"\n}', status: 'pending', expiresInSecs: 1742, createdAt: now - 58000, groupKey: 'git push origin main',
    },
    {
      id: 'apr_2', taskId: 'tsk_impl', kind: 'file', risk: 'write', summary: 'Apply patch to src/routes/export.ts (+38 −4)', cwd: 'C:\\ProjectC\\HiveRoute',
      details: 'File change approval requested by the coder agent.',
      diff: [
        { kind: 'hunk', text: '@@ -1,6 +1,18 @@' },
        { kind: 'ctx', text: 'import { Router } from "express";' },
        { kind: 'del', text: '-import { rowsToCsv } from "../lib/server/csv";' },
        { kind: 'add', text: '+import { rowsToCsv, CsvStream } from "../lib/server/csv";' },
        { kind: 'ctx', text: 'const router = Router();' },
        { kind: 'add', text: '+router.get("/export.csv", async (req, res) => {' },
        { kind: 'add', text: '+  res.setHeader("Content-Type", "text/csv; charset=utf-8");' },
        { kind: 'add', text: '+  const stream = new CsvStream(res, { escapeQuotes: true });' },
        { kind: 'add', text: '+  await stream.pipeRows(await loadRows(req));' },
        { kind: 'add', text: '+  stream.end();' },
        { kind: 'add', text: '+});' },
      ],
      status: 'pending', expiresInSecs: 1640, createdAt: now - 42000, groupKey: 'src/routes/export.ts',
    },
    {
      id: 'apr_3', taskId: 'tsk_tests', kind: 'command', risk: 'read', summary: 'Run command: cargo test --workspace', command: 'cargo test --workspace', cwd: 'C:\\ProjectC\\HiveRoute',
      details: '{"command":"cargo test --workspace"}', status: 'allowed', createdAt: now - 210000, groupKey: 'cargo test --workspace',
    },
    {
      id: 'apr_4', taskId: 'tsk_broken', kind: 'command', risk: 'outside_project', summary: 'Run command: Remove-Item -Recurse -Force C:\\Users', command: 'Remove-Item -Recurse -Force C:\\Users',
      details: 'Denied by default command policy (outside project).', status: 'denied', createdAt: now - 480000, groupKey: 'outside',
    },
  ];

  const decisions: RouterDecisionItem[] = [
    makeDecision({ id: 'dec_1', turnId: 'trn_1', taskId: 'tsk_impl', goal: 'Implement CSV export endpoint', provider: 'codex', model: 'runtime-deep', createdAt: now - 160000 }),
    makeDecision({
      id: 'dec_2', turnId: 'trn_2', taskId: 'tsk_tests', goal: 'Add CSV export tests', provider: 'codex', model: 'runtime-fast', effort: 'low', tier: 'low',
      reason: 'exploration: explored cheaper cell featurexlow (n=24, success=0.92) selected runtime-fast at tier low (cost ~1.50%)',
      confidence: 0.72, estLowPct: 1.2, estExpectedPct: 1.5, estHighPct: 2.3,
      alternatives: [{ provider: 'codex', model: 'runtime-deep', tier: 'medium', score: 103.1, estCostPct: 3.0 }],
      rules: [
        { rule: 'required_tier', detail: 'complexity=2 task_type=tests mode=Balanced deep=false escalation=0 -> low' },
        { rule: 'bandit_exploration', detail: 'featurexlow (n=24, success=0.92)' },
      ],
      limits: { pressure: 0.02, tightestRemainingPct: 61, weeklyRemainingPct: 61, reserveActive: false, critical: false, hardStop: false },
      bandit: { fired: true, reason: 'explored cheaper cell featurexlow (n=24, success=0.92)', chosenCell: 'featurexlow' },
      createdAt: now - 95000,
    }),
    makeDecision({
      id: 'dec_3', turnId: 'trn_3', taskId: 'tsk_audit', goal: 'Audit authentication flow', provider: 'codex', model: 'runtime-deep', effort: 'high', tier: 'high',
      reason: 'rate_limited: switched from codex/runtime-deep to codex/runtime-fast via fallback step 1',
      confidence: 0.55, estLowPct: 4.8, estExpectedPct: 6.0, estHighPct: 9.6,
      alternatives: [{ provider: 'local', model: 'qwen2.5-coder-14b', tier: 'medium', score: 96.4, estCostPct: 0.0 }],
      rules: [
        { rule: 'required_tier', detail: 'complexity=4 task_type=security mode=Balanced deep=true escalation=0 -> high' },
        { rule: 'fallback_chain', detail: '429 Too Many Requests: switched from codex/runtime-deep to codex/runtime-fast via fallback step 1' },
      ],
      limits: { pressure: 0.38, tightestRemainingPct: 61, weeklyRemainingPct: 61, reserveActive: false, critical: false, hardStop: false },
      bandit: { fired: false, reason: 'bandit skipped: limit fallback' },
      outcome: 'failed', wrong: true, error: '429 Too Many Requests (rate limit exceeded)', createdAt: now - 620000, durationMs: 41200,
    }),
    makeDecision({
      id: 'dec_4', turnId: 'trn_4', taskId: 'tsk_docs', goal: 'Document CSV export endpoint', provider: 'codex', model: 'runtime-fast', effort: 'low', tier: 'low',
      reason: 'tier low for complexity 2 / docs (score 101.8, cost ~1.50%, pressure 0.02)', confidence: 0.9, estLowPct: 1.2, estExpectedPct: 1.5, estHighPct: 2.3,
      alternatives: [], rules: [{ rule: 'required_tier', detail: 'complexity=2 task_type=docs mode=Balanced deep=false escalation=0 -> low' }],
      createdAt: now - 1500000, durationMs: 35100,
    }),
    makeDecision({
      id: 'dec_5', turnId: 'trn_5', taskId: 'tsk_explore', goal: 'Explore project context', provider: 'codex', model: 'runtime-fast', effort: 'low', tier: 'low',
      reason: 'tier low for complexity 2 / research (score 100.2, cost ~1.50%, pressure 0.02)', confidence: 0.88, estLowPct: 1.2, estExpectedPct: 1.5, estHighPct: 2.3,
      alternatives: [], rules: [{ rule: 'required_tier', detail: 'complexity=2 task_type=research mode=Balanced deep=false escalation=0 -> low' }],
      createdAt: now - 3600000, durationMs: 42100,
    }),
  ];

  const stats: StatsUi = {
    rows: [
      { provider: 'codex', model: 'runtime-deep', tier: 'medium', taskType: 'feature', turns: 34, successes: 31, successRate: 0.912, avgCostPct: 3.0, totalCostPct: 102.0 },
      { provider: 'codex', model: 'runtime-deep', tier: 'high', taskType: 'security', turns: 14, successes: 12, successRate: 0.857, avgCostPct: 6.0, totalCostPct: 84.0 },
      { provider: 'codex', model: 'runtime-fast', tier: 'low', taskType: 'feature', turns: 42, successes: 40, successRate: 0.952, avgCostPct: 1.5, totalCostPct: 63.0 },
      { provider: 'codex', model: 'runtime-fast', tier: 'low', taskType: 'docs', turns: 28, successes: 27, successRate: 0.964, avgCostPct: 1.4, totalCostPct: 39.2 },
      { provider: 'local', model: 'qwen2.5-coder-14b', tier: 'medium', taskType: 'tests', turns: 22, successes: 17, successRate: 0.773, avgCostPct: 0.0, totalCostPct: 0.0 },
      { provider: 'api', model: 'deepseek-chat', tier: 'medium', taskType: 'bugfix', turns: 8, successes: 7, successRate: 0.875, avgCostPct: 1.5, totalCostPct: 12.0 },
    ],
    savings: {
      totalTurns: 180, turnsWithCostData: 169, measuredTurns: 142, estimatedTurns: 27, baselineCostPct: 1080, actualCostPct: 612.5, savedPct: 467.5, coverageRatio: 0.939,
      methodology: 'For each turn with cost data, saved_pct = max(0, baseline_cost_pct - actual_cost_pct), where baseline is the configured cost of the highest tier and actual is the measured weekly limit delta (or router estimate, marked estimated). Turns without cost data are excluded and counted in coverage.',
    },
    trend: [
      { label: 'W1', baselinePct: 38, actualPct: 21 },
      { label: 'W2', baselinePct: 46, actualPct: 26 },
      { label: 'W3', baselinePct: 52, actualPct: 29 },
      { label: 'W4', baselinePct: 44, actualPct: 25 },
      { label: 'W5', baselinePct: 61, actualPct: 34 },
      { label: 'W6', baselinePct: 58, actualPct: 31 },
      { label: 'W7', baselinePct: 65, actualPct: 36 },
      { label: 'W8', baselinePct: 57, actualPct: 30 },
    ],
  };

  const memory: MemoryFactUi[] = [
    { id: 'mem_1', text: 'Tests run with pnpm test from the repository root.', kind: 'command', confirmed: true, source: 'explorer', createdAt: now - 7200000 },
    { id: 'mem_2', text: 'Do not touch legacy/ — it is frozen until Q3.', kind: 'constraint', confirmed: true, source: 'user', createdAt: now - 86400000 },
    { id: 'mem_3', text: 'CSV streaming uses backpressure via CsvStream.pipeRows.', kind: 'architecture', confirmed: true, source: 'coder', createdAt: now - 300000 },
    { id: 'mem_4', text: 'Prefer route handlers in src/routes with zod validation.', kind: 'convention', confirmed: false, source: 'coder', createdAt: now - 120000 },
    { id: 'mem_5', text: 'pnpm lint uses the new flat ESLint config.', kind: 'command', confirmed: false, source: 'explorer', createdAt: now - 90000 },
  ];

  return {
    projects: [
      { id: projectId, name: 'HiveRoute', rootPath: 'C:\\ProjectC\\HiveRoute', branch: 'feat/csv-export' },
      { id: 'prj_atlas', name: 'Atlas API', rootPath: 'C:\\ProjectC\\AtlasApi', branch: 'main' },
    ],
    activeProjectId: projectId,
    threads,
    tasks,
    limits,
    approvals,
    decisions,
    stats,
    settings: demoSettings(),
    doctor: demoDoctor(),
    memory,
    artifacts: [
      { id: 'art_1', name: 'csv-export-empty-state.png', kind: 'image', mime: 'image/png', sizeLabel: '184 KB', createdAt: now - 400000 },
      { id: 'art_2', name: 'security-hardening.diff', kind: 'diff', mime: 'text/x-diff', sizeLabel: '12 KB', createdAt: now - 600000 },
      { id: 'art_3', name: 'verification-report.json', kind: 'report', mime: 'application/json', sizeLabel: '3 KB', createdAt: now - 30000 },
    ],
    blackboard: [
      'CSV writer lives in src/lib/server/csv.ts',
      'Tests run with `pnpm test`',
      'Route handlers are under src/routes/',
      'Streams rows with backpressure; handles quoted commas',
    ],
    notifications: [],
    views: { cards: 0 },
    providers: demoProviders(),
    update: null,
  };
}
