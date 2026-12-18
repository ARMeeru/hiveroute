export type UiTaskStatus =
  | 'pending'
  | 'running'
  | 'waiting_approval'
  | 'done'
  | 'failed'
  | 'deferred'
  | 'paused'
  | 'cancelled'
  | 'blocked';

export type Role = 'planner' | 'coder' | 'reviewer' | 'tester' | 'explorer' | 'integrator' | 'doc-writer';
export type RiskLevel = 'read' | 'write' | 'network' | 'outside_project';
export type ApprovalKind = 'command' | 'file' | 'permissions';
export type ApprovalStatus = 'pending' | 'allowed' | 'denied' | 'session';
export type RoutingMode = 'cost' | 'balanced' | 'quality';

export interface ProjectUi {
  id: string;
  name: string;
  rootPath: string;
  branch: string;
}

export interface ThreadSummary {
  id: string;
  projectId: string;
  title: string;
  status: UiTaskStatus;
  provider: string;
  model: string;
  updatedAt: number;
  taskCount: number;
}

export interface UiTask {
  id: string;
  projectId: string;
  threadId: string;
  title: string;
  prompt: string;
  role: Role;
  status: UiTaskStatus;
  provider: string;
  model: string;
  effort: 'low' | 'medium' | 'high';
  tier: 'micro' | 'low' | 'medium' | 'high';
  progress: number;
  currentAction: string;
  tokens: number;
  costPct: number;
  elapsedMs: number;
  deps: string[];
  claimedFiles: string[];
  facts: string[];
  error?: string;
  pinned?: boolean;
  approvalId?: string;
  startedAt: number;
}

export interface LimitWindowUi {
  id: 'five_hour' | 'weekly';
  kind: '5h' | 'weekly';
  usedPct: number;
  remainingPct: number;
  resetsAtMs: number | null;
}

export interface DiffLine {
  kind: 'add' | 'del' | 'ctx' | 'hunk';
  text: string;
}

export interface ApprovalItem {
  id: string;
  taskId: string;
  kind: ApprovalKind;
  risk: RiskLevel;
  summary: string;
  command?: string;
  cwd?: string;
  details: string;
  diff?: DiffLine[];
  status: ApprovalStatus;
  expiresInSecs?: number;
  createdAt: number;
  groupKey: string;
}

export interface CandidateScore {
  provider: string;
  model: string;
  tier: string;
  eligible: boolean;
  score: number;
  rejectedReason?: string;
}

export interface RouterRuleTrace {
  rule: string;
  detail: string;
}

export interface RouterDecisionItem {
  id: string;
  turnId: string;
  taskId: string;
  goal: string;
  provider: string;
  model: string;
  effort: string;
  tier: string;
  reason: string;
  confidence: number;
  estLowPct: number;
  estExpectedPct: number;
  estHighPct: number;
  alternatives: { provider: string; model: string; tier: string; score: number; estCostPct: number }[];
  rules: RouterRuleTrace[];
  candidates: CandidateScore[];
  limits: { pressure: number; tightestRemainingPct: number; weeklyRemainingPct?: number; reserveActive: boolean; critical: boolean; hardStop: boolean };
  hysteresis?: { keptCurrent: boolean; currentScore: number; challengerScore: number; margin: number; current: string; challenger: string };
  bandit: { fired: boolean; reason: string; chosenCell?: string };
  outcome: 'success' | 'failed' | 'pending';
  wrong: boolean;
  error?: string;
  createdAt: number;
  durationMs: number;
}

export interface StatRow {
  provider: string;
  model: string;
  tier: string;
  taskType: string;
  turns: number;
  successes: number;
  successRate: number;
  avgCostPct: number;
  totalCostPct: number;
}

export interface SavingsSummaryUi {
  totalTurns: number;
  turnsWithCostData: number;
  measuredTurns: number;
  estimatedTurns: number;
  baselineCostPct: number;
  actualCostPct: number;
  savedPct: number;
  coverageRatio: number;
  methodology: string;
}

export interface StatsUi {
  rows: StatRow[];
  savings: SavingsSummaryUi;
  trend: { label: string; baselinePct: number; actualPct: number }[];
}

export interface MemoryFactUi {
  id: string;
  text: string;
  kind: 'command' | 'constraint' | 'architecture' | 'convention';
  confirmed: boolean;
  source: string;
  createdAt: number;
}

export interface NotificationItem {
  id: string;
  tone: 'info' | 'success' | 'warning' | 'error';
  message: string;
  createdAt: number;
}

export interface DoctorCheckUi {
  name: string;
  status: 'ok' | 'warn' | 'fail';
  detail: string;
}

export interface ProviderModeUi {
  id: string;
  label: string;
  transport: string;
  providerId: string;
  execution: boolean;
  connectable: boolean;
  installed: boolean;
  authenticated: boolean | null;
  connected: boolean;
  loginCommand?: string | null;
  installCommand?: string | null;
  installUrl?: string | null;
  credentialKey?: string | null;
  baseUrl?: string | null;
  docsUrl?: string | null;
  notes?: string | null;
  command?: string[] | null;
}

export interface ProviderCatalogEntryUi {
  id: string;
  name: string;
  category: 'agent' | 'api' | 'local' | 'acp';
  description: string;
  docsUrl: string;
  installUrl?: string | null;
  installCommand?: string | null;
  installed: boolean;
  connected: boolean;
  modes: ProviderModeUi[];
}

export interface ProviderModelUi {
  id: string;
  provider: string;
  displayName: string;
  defaultEffort: string;
  supportedEfforts: string[];
  contextWindow: number;
  supportsTools: boolean;
  supportsVision: boolean;
  costClass: string; // free | subscription | metered
  enabled: boolean;
}

export interface ProviderModelsResultUi {
  provider: string;
  models: ProviderModelUi[];
  error: string | null;
}

export interface UpdateCheckUi {
  current: string;
  latest: string | null;
  updateAvailable: boolean;
  releaseUrl: string | null;
  releaseName: string | null;
  publishedAt: string | null;
  notes: string | null;
  assetName: string | null;
  assetUrl: string | null;
  checksumUrl: string | null;
  checkedAt: string;
  error: string | null;
}

export interface InstallUpdateUi {
  updated: boolean;
  current: string;
  latest: string | null;
  installedPath: string | null;
  restartRequired: boolean;
  message: string;
  error: string | null;
}

export interface ProviderHealthUi {
  provider: string;
  state: 'closed' | 'open' | 'half_open';
  available: boolean;
  consecutiveFailures: number;
  lastError?: string;
}

export interface RoleSetting {
  provider: string;
  model: string;
  effort: 'low' | 'medium' | 'high';
  permissions: 'read-only' | 'workspace-write' | 'full-access';
}

export interface FallbackStepUi {
  kind: 'tier' | 'local' | 'paid_api';
  label: string;
  tier?: string;
  enabled: boolean;
}

export interface SettingsUi {
  theme: 'dark' | 'light' | 'system';
  language: 'en' | 'ru';
  mode: RoutingMode;
  reservePct: number;
  lowLimitPct: number;
  criticalLimitPct: number;
  hardStopPct: number;
  explorationRate: number;
  allowPaidApi: boolean;
  pinnedModel: string;
  pinnedEffort: 'auto' | 'low' | 'medium' | 'high';
  roles: Record<string, RoleSetting>;
  fallback: FallbackStepUi[];
  securityProfile: 'read-only' | 'workspace-write' | 'full-access';
  networkPolicy: 'deny' | 'allowlist';
  blockSecrets: boolean;
  autoAllowReadOnly: boolean;
  sessionMinutes: number;
  commandPolicy: { deny: string[]; ask: string[]; allow: string[] };
  hooks: { preTask: string; postTurn: string; onFailure: string; onLimit: string; onSwitch: string };
  mcpServers: { name: string; transport: string; enabled: boolean; health: 'ok' | 'missing' }[];
  notifications: boolean;
  tray: boolean;
  retentionDays: number;
  artifactQuotaMb: number;
}

export interface DoctorUi {
  status: 'ok' | 'degraded' | 'fail';
  checks: DoctorCheckUi[];
  versions: { hive: string; protocol: string; codex: string; git: string; node: string };
  paths: { dataDir: string; dbPath: string; configPath: string; snapshots: string };
  metrics: { routingLatencyMs: number; queueDepth: number; eventLagMs: number; coreRssMb: number; uiRssMb: number };
  auditOk: boolean;
}

export interface PlanTaskUi {
  id: string;
  title: string;
  role: Role;
  tier: string;
  provider: string;
  model: string;
  effort: string;
  deps: string[];
  claimedFiles: string[];
  estLowPct: number;
  estHighPct: number;
}

export interface PlanPreviewUi {
  goal: string;
  recipe?: string;
  tasks: PlanTaskUi[];
  criticalPath: string[];
  totalLowPct: number;
  totalHighPct: number;
  warnings: string[];
  weeklyRemainingAfterPct: number;
}

export interface RunOptionsUi {
  mode: RoutingMode;
  providerPin?: string;
  modelPin?: string;
  effortPin?: 'low' | 'medium' | 'high';
  budgetPct?: number;
  urgent?: boolean;
  recipe?: string;
  attachments?: { id: string; name: string; sizeBytes: number; warning?: string }[];
}

export interface UiSnapshot {
  projects: ProjectUi[];
  activeProjectId: string;
  threads: ThreadSummary[];
  tasks: UiTask[];
  limits: LimitWindowUi[];
  approvals: ApprovalItem[];
  decisions: RouterDecisionItem[];
  stats: StatsUi;
  settings: SettingsUi;
  doctor: DoctorUi;
  memory: MemoryFactUi[];
  artifacts: { id: string; name: string; kind: 'image' | 'diff' | 'report'; mime: string; sizeLabel: string; createdAt: number }[];
  blackboard: string[];
  notifications: NotificationItem[];
  views: { cards: number };
  providers: ProviderCatalogEntryUi[];
  update: UpdateCheckUi | null;
}

export type Unsubscribe = () => void;

export interface HiveBridge {
  getSnapshot(): UiSnapshot;
  subscribe(listener: (snap: UiSnapshot) => void): Unsubscribe;
  submitTask(goal: string, options: RunOptionsUi): Promise<void>;
  previewPlan(goal: string, recipe?: string): Promise<PlanPreviewUi>;
  confirmPlan(plan: PlanPreviewUi): Promise<void>;
  decideApproval(id: string, decision: 'allow' | 'deny' | 'session'): Promise<void>;
  pauseTask(id: string): Promise<void>;
  resumeTask(id: string): Promise<void>;
  stopTask(id: string): Promise<void>;
  retryTask(id: string, otherModel?: boolean): Promise<void>;
  switchTaskModel(id: string, model: string, provider?: string): Promise<void>;
  rollbackTask(id: string): Promise<void>;
  stopSwarm(): Promise<void>;
  markDecisionWrong(id: string, wrong: boolean): Promise<void>;
  updateSettings(patch: Partial<SettingsUi>): Promise<void>;
  confirmMemory(id: string): Promise<void>;
  runDoctor(): Promise<void>;
  resetDemo(): Promise<void>;
  tickOnce(): void;
  dispose(): void;
  refreshProviders?(): Promise<void>;
  refreshFromCore?(): Promise<void>;
  connectProvider?(providerId: string, modeId: string, secret?: string): Promise<void>;
  disconnectProvider?(providerId: string, modeId: string): Promise<void>;
  listProviderModels?(providerId: string): Promise<ProviderModelsResultUi>;
  setModelEnabled?(providerId: string, modelId: string, enabled: boolean): Promise<{ provider: string; model: string; enabled: boolean }>;
  openUrl?(url: string): Promise<void>;
  checkUpdate?(): Promise<void>;
  installUpdate?(): Promise<void>;
  openSuggestion?(): Promise<void>;
}
