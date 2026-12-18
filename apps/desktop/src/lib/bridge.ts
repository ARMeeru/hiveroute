import { estimateTaskPreview } from './format';
import { createInitialSnapshot, defaultDoctor } from './mockData';
import type {
  ApprovalItem,
  HiveBridge,
  InstallUpdateUi,
  LimitWindowUi,
  PlanPreviewUi,
  PlanTaskUi,
  ProviderCatalogEntryUi,
  ProviderModelUi,
  ProviderModelsResultUi,
  Role,
  RouterDecisionItem,
  RunOptionsUi,
  SettingsUi,
  UiSnapshot,
  UiTask,
  Unsubscribe,
  UpdateCheckUi,
} from './types';

const TICK_MS = 700;

function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

function modelForTier(tier: string): { provider: string; model: string; effort: 'low' | 'medium' | 'high' } {
  if (tier === 'high') return { provider: 'codex', model: 'runtime-deep', effort: 'high' };
  if (tier === 'medium') return { provider: 'codex', model: 'runtime-deep', effort: 'medium' };
  return { provider: 'codex', model: 'runtime-fast', effort: 'low' };
}

function tierForModel(model: string, effort?: string): { tier: 'low' | 'medium' | 'high'; effort: 'low' | 'medium' | 'high' } {
  if (model.includes('deep')) {
    const e = effort === 'high' || effort === 'low' || effort === 'medium' ? effort : 'medium';
    return { tier: e === 'high' ? 'high' : 'medium', effort: e };
  }
  if (model.includes('local') || model.includes('qwen')) return { tier: 'medium', effort: 'medium' };
  const e = effort === 'high' || effort === 'low' || effort === 'medium' ? effort : 'low';
  return { tier: 'low', effort: e };
}

export class MockBridge implements HiveBridge {
  protected snapshot: UiSnapshot;
  private listeners = new Set<(snap: UiSnapshot) => void>();
  private timer: ReturnType<typeof setInterval> | null = null;
  private seq = 100;
  private providerModels = new Map<string, ProviderModelUi[]>();

  constructor(initial?: UiSnapshot) {
    this.snapshot = initial ?? createInitialSnapshot(Date.now());
  }

  getSnapshot(): UiSnapshot {
    return this.snapshot;
  }

  subscribe(listener: (snap: UiSnapshot) => void): Unsubscribe {
    this.listeners.add(listener);
    listener(this.snapshot);
    if (this.listeners.size === 1) this.syncTimer();
    return () => {
      this.listeners.delete(listener);
      if (this.listeners.size === 0) this.stopTimer();
    };
  }

  protected emit() {
    const copy = clone(this.snapshot);
    for (const l of this.listeners) l(copy);
  }

  protected notify(message: string, tone: 'info' | 'success' | 'warning' | 'error' = 'info') {
    this.snapshot.notifications = [
      { id: `ntf_${this.seq++}`, tone, message, createdAt: Date.now() },
      ...this.snapshot.notifications,
    ].slice(0, 6);
  }

  protected nextId(prefix: string): string {
    return `${prefix}_${this.seq++}`;
  }

  protected hasRunning(): boolean {
    return this.snapshot.tasks.some((t) => t.status === 'running');
  }

  protected syncTimer() {
    if (this.listeners.size === 0) {
      this.stopTimer();
      return;
    }
    if (this.hasRunning()) this.startTimer();
    else this.stopTimer();
  }

  protected startTimer() {
    if (this.timer !== null) return;
    this.timer = setInterval(() => this.tickOnce(), TICK_MS);
  }

  protected stopTimer() {
    if (this.timer !== null) {
      clearInterval(this.timer);
      this.timer = null;
    }
  }

  dispose() {
    this.stopTimer();
    this.listeners.clear();
  }

  private updateLimitsAfterCost(costPct: number) {
    const delta = Math.max(0.05, costPct * 0.12);
    this.snapshot.limits = this.snapshot.limits.map((w) => {
      const used = Math.min(100, w.usedPct + (w.kind === '5h' ? delta * 1.6 : delta));
      return { ...w, usedPct: used, remainingPct: 100 - used };
    });
  }

  tickOnce() {
    const now = Date.now();
    const tasks = this.snapshot.tasks;
    const startReady = () => {
      for (const t of tasks) {
        if (t.status !== 'pending') continue;
        const depsDone = t.deps.every((d) => tasks.find((x) => x.id === d)?.status === 'done');
        if (depsDone) {
          t.status = 'running';
          t.progress = Math.max(t.progress, 0.04);
          t.currentAction = 'Planning and reading context';
          t.startedAt = now;
        }
      }
    };
    // Start pending tasks whose dependencies are all done.
    startReady();
    for (const t of tasks) {
      if (t.status !== 'running') continue;
      const speed = t.role === 'doc-writer' ? 0.18 : t.role === 'reviewer' ? 0.12 : 0.075;
      t.progress = Math.min(1, t.progress + speed);
      t.elapsedMs += TICK_MS;
      t.tokens += Math.round(380 + speed * 2200);
      t.costPct = Math.round((t.costPct + 0.08) * 100) / 100;
      if (t.progress >= 1) {
        t.progress = 1;
        t.status = 'done';
        t.currentAction = 'Completed';
        t.facts = [...t.facts, `Completed via ${t.provider}/${t.model} (${t.tier} tier)`].slice(-4);
        this.snapshot.blackboard = [t.facts[0] ?? `${t.title} completed`, ...this.snapshot.blackboard].slice(0, 12);
        this.updateLimitsAfterCost(t.costPct);
        const dec = this.snapshot.decisions.find((d) => d.taskId === t.id);
        if (dec) {
          dec.outcome = 'success';
          dec.durationMs = t.elapsedMs;
        }
        const thread = this.snapshot.threads.find((th) => th.id === t.threadId);
        if (thread && !tasks.some((x) => x.threadId === thread.id && x.status === 'running' || x.threadId === thread.id && x.status === 'waiting_approval')) {
          thread.status = tasks.some((x) => x.threadId === thread.id && x.status === 'failed') ? 'failed' : 'done';
        }
        this.notify(`Task complete: ${t.title}`, 'success');
      } else if (t.progress > 0.75) {
        t.currentAction = `Running checks for ${t.claimedFiles[0] ?? t.title}`;
      } else if (t.progress > 0.45) {
        t.currentAction = `Editing ${t.claimedFiles[0] ?? 'project files'}`;
      } else {
        t.currentAction = 'Reading context and planning';
      }
    }
    // Cascade: start pending tasks whose dependencies completed in this tick.
    startReady();
    // Block pending tasks whose dependency failed/cancelled.
    for (const t of tasks) {
      if (t.status !== 'pending') continue;
      const depFailed = t.deps.some((d) => {
        const s = tasks.find((x) => x.id === d)?.status;
        return s === 'failed' || s === 'cancelled' || s === 'blocked';
      });
      if (depFailed) {
        t.status = 'blocked';
        t.error = 'Dependency did not complete';
        t.currentAction = 'Blocked by dependency';
      }
    }
    if (this.hasRunning()) this.startTimer();
    else this.stopTimer();
    this.emit();
  }

  private addDecisionForTask(task: UiTask, goal: string, mode: string, pinned: boolean): RouterDecisionItem {
    const dec: RouterDecisionItem = {
      id: this.nextId('dec'),
      turnId: this.nextId('trn'),
      taskId: task.id,
      goal,
      provider: task.provider,
      model: task.model,
      effort: task.effort,
      tier: task.tier,
      reason: pinned
        ? `manual pin: ${task.provider} / ${task.model} (${task.tier}, effort ${task.effort})`
        : `tier ${task.tier} for ${goal.slice(0, 48)} (score 103.4, cost ~${(task.costPct + 2.4).toFixed(2)}%, pressure 0.02)`,
      confidence: pinned ? 1 : 0.84,
      estLowPct: Math.round((task.costPct + 2.4) * 0.8 * 100) / 100,
      estExpectedPct: task.costPct + 2.4,
      estHighPct: Math.min(100, Math.round((task.costPct + 2.4) * 1.6 * 100) / 100),
      alternatives: [
        { provider: 'codex', model: task.model === 'runtime-deep' ? 'runtime-fast' : 'runtime-deep', tier: task.tier === 'high' ? 'medium' : 'low', score: 99.1, estCostPct: task.tier === 'high' ? 3.0 : 1.5 },
        { provider: 'local', model: 'qwen2.5-coder-14b', tier: 'medium', score: 97.4, estCostPct: 0 },
      ],
      rules: [
        { rule: pinned ? 'manual_pin' : 'required_tier', detail: pinned ? `pinned ${task.provider} / ${task.model}` : `complexity=3 task_type=feature mode=${mode} -> ${task.tier}` },
        { rule: 'limit_pressure', detail: `weekly_remaining=${Math.round(this.snapshot.limits[1]?.remainingPct ?? 61)}% pressure=0.02` },
      ],
      candidates: [
        { provider: task.provider, model: task.model, tier: task.tier, eligible: true, score: 103.4 },
        { provider: 'codex', model: task.model === 'runtime-deep' ? 'runtime-fast' : 'runtime-deep', tier: task.tier === 'high' ? 'medium' : 'low', eligible: true, score: 99.1 },
        { provider: 'api', model: 'deepseek-chat', tier: 'medium', eligible: false, score: 0, rejectedReason: 'paid API not allowed' },
      ],
      limits: { pressure: 0.02, tightestRemainingPct: Math.round(this.snapshot.limits[1]?.remainingPct ?? 61), weeklyRemainingPct: Math.round(this.snapshot.limits[1]?.remainingPct ?? 61), reserveActive: false, critical: false, hardStop: false },
      bandit: { fired: false, reason: 'history samples 12 < minimum 20' },
      outcome: 'pending',
      wrong: false,
      createdAt: Date.now(),
      durationMs: 0,
    };
    this.snapshot.decisions = [dec, ...this.snapshot.decisions];
    return dec;
  }

  private createTask(goal: string, options: RunOptionsUi, role: Role, deps: string[], claimedFiles: string[], titleOverride?: string): UiTask {
    const title = titleOverride ?? (goal.length > 52 ? `${goal.slice(0, 49)}…` : goal);
    const est = estimateTaskPreview({ goal, mode: options.mode, tier: undefined });
    let tier = est.tier as 'micro' | 'low' | 'medium' | 'high';
    let modelInfo = modelForTier(tier);
    let pinned = false;
    if (options.modelPin) {
      pinned = true;
      const p = options.modelPin.includes('local') || options.modelPin.includes('qwen') ? { provider: 'local', model: options.modelPin, effort: 'medium' as const } : { provider: 'codex', model: options.modelPin, effort: options.effortPin ?? modelForTier(tier).effort };
      const tf = tierForModel(p.model, p.effort);
      tier = tf.tier;
      modelInfo = { provider: options.providerPin ?? p.provider, model: p.model, effort: tf.effort };
    } else if (options.providerPin === 'local') {
      pinned = true;
      tier = 'medium';
      modelInfo = { provider: 'local', model: 'qwen2.5-coder-14b', effort: 'medium' };
    } else if (options.effortPin) {
      modelInfo = { ...modelInfo, effort: options.effortPin };
    }
    const id = this.nextId('tsk');
    const threadId = this.nextId('thr');
    const task: UiTask = {
      id,
      projectId: this.snapshot.activeProjectId,
      threadId,
      title,
      prompt: goal,
      role,
      status: deps.length === 0 ? 'running' : 'pending',
      provider: modelInfo.provider,
      model: modelInfo.model,
      effort: modelInfo.effort,
      tier: tier === 'micro' ? 'low' : tier,
      progress: deps.length === 0 ? 0.04 : 0,
      currentAction: deps.length === 0 ? 'Planning and reading context' : 'Queued — waiting on dependencies',
      tokens: 0,
      costPct: 0,
      elapsedMs: 0,
      deps,
      claimedFiles,
      facts: [],
      pinned,
      startedAt: Date.now(),
    };
    this.snapshot.tasks.push(task);
    this.snapshot.threads.unshift({
      id: threadId,
      projectId: this.snapshot.activeProjectId,
      title,
      status: task.status === 'running' ? 'running' : 'pending',
      provider: task.provider,
      model: task.model,
      updatedAt: Date.now(),
      taskCount: 1,
    });
    this.addDecisionForTask(task, goal, options.mode, pinned);
    // Resolve any attached image directly to the vision-capable runtime-deep model.
    const hasImage = (options.attachments ?? []).length > 0;
    if (hasImage) {
      task.model = 'runtime-deep';
      task.provider = options.providerPin ?? 'codex';
      task.effort = 'medium';
      task.tier = 'medium';
    }
    return task;
  }

  async submitTask(goal: string, options: RunOptionsUi): Promise<void> {
    const trimmed = goal.trim();
    if (!trimmed) return;
    const task = this.createTask(trimmed, options, 'coder', [], ['src/']);
    this.notify(`New task queued: ${task.title}`, 'info');
    for (const att of options.attachments ?? []) {
      this.snapshot.artifacts.unshift({
        id: att.id,
        name: att.name,
        kind: 'image',
        mime: att.name.endsWith('.png') ? 'image/png' : att.name.endsWith('.webp') ? 'image/webp' : 'image/jpeg',
        sizeLabel: `${Math.max(1, Math.round(att.sizeBytes / 1024))} KB`,
        createdAt: Date.now(),
      });
      if (att.warning) this.notify(att.warning, 'warning');
    }
    this.syncTimer();
    this.emit();
  }

  async previewPlan(goal: string, recipe?: string): Promise<PlanPreviewUi> {
    const g = goal.trim() || 'New task';
    const effRecipe = recipe && recipe !== 'auto' && recipe !== 'generic' ? recipe : undefined;
    const isBug = effRecipe === 'bugfix' || /bug|fix|failing|error|regress|баг|ошиб/i.test(g);
    const isAudit = effRecipe === 'security-audit' || /audit|security|аудит/i.test(g);
    const definitions: { id: string; title: string; role: Role; deps: string[]; claims: string[]; tier: 'low' | 'medium' | 'high' }[] = isAudit
      ? [
          { id: 'scan-auth', title: 'Audit auth & secrets', role: 'explorer', deps: [], claims: [], tier: 'low' },
          { id: 'scan-deps', title: 'Audit dependencies', role: 'explorer', deps: [], claims: [], tier: 'low' },
          { id: 'remediate', title: 'Apply security fixes', role: 'coder', deps: ['scan-auth', 'scan-deps'], claims: ['src'], tier: 'high' },
          { id: 'verify', title: 'Security review of fixes', role: 'reviewer', deps: ['remediate'], claims: [], tier: 'medium' },
          { id: 'report', title: 'Write security report', role: 'doc-writer', deps: ['verify'], claims: ['docs'], tier: 'low' },
        ]
      : isBug
        ? [
            { id: 'explore', title: 'Explore and locate the bug', role: 'explorer', deps: [], claims: [], tier: 'low' },
            { id: 'fix', title: 'Implement focused fix', role: 'coder', deps: ['explore'], claims: ['src'], tier: 'medium' },
            { id: 'tests', title: 'Add regression tests', role: 'tester', deps: ['explore'], claims: ['tests'], tier: 'low' },
            { id: 'review', title: 'Review fix and tests', role: 'reviewer', deps: ['fix', 'tests'], claims: [], tier: 'medium' },
          ]
        : [
            { id: 'explore', title: 'Explore project context', role: 'explorer', deps: [], claims: [], tier: 'low' },
            { id: 'implement', title: 'Implement the change', role: 'coder', deps: ['explore'], claims: ['src'], tier: 'medium' },
            { id: 'tests', title: 'Add or update tests', role: 'tester', deps: ['explore'], claims: ['tests'], tier: 'low' },
            { id: 'docs', title: 'Update documentation', role: 'doc-writer', deps: ['explore'], claims: ['docs', 'README.md'], tier: 'low' },
            { id: 'review', title: 'Review the change', role: 'reviewer', deps: ['implement', 'tests', 'docs'], claims: [], tier: 'medium' },
          ];
    const costs: Record<string, number> = { low: 1.5, medium: 3.0, high: 6.0 };
    const tasks: PlanTaskUi[] = definitions.map((d) => {
      const c = costs[d.tier];
      const m = modelForTier(d.tier);
      return {
        id: d.id,
        title: d.title,
        role: d.role,
        tier: d.tier,
        provider: m.provider,
        model: m.model,
        effort: m.effort,
        deps: d.deps,
        claimedFiles: d.claims,
        estLowPct: c * 0.8,
        estHighPct: c * 1.6,
      };
    });
    const totalLowPct = tasks.reduce((s, t) => s + t.estLowPct, 0);
    const totalHighPct = tasks.reduce((s, t) => s + t.estHighPct, 0);
    const weeklyRemaining = this.snapshot.limits.find((l) => l.kind === 'weekly')?.remainingPct ?? 100;
    const warnings: string[] = [];
    if (totalHighPct > weeklyRemaining) {
      warnings.push(`High estimate ${totalHighPct.toFixed(1)}% exceeds weekly remaining ${weeklyRemaining.toFixed(0)}% — reserve policy may defer or switch to fallback.`);
    } else if (weeklyRemaining - totalHighPct < this.snapshot.settings.reservePct) {
      warnings.push(`This plan may cross the ${this.snapshot.settings.reservePct}% weekly reserve; costly tiers need confirmation.`);
    }
    if (!this.snapshot.settings.allowPaidApi) warnings.push('Paid API fallbacks are disabled; plan relies on Codex subscription and local models.');
    const criticalPath = isAudit
      ? ['scan-auth', 'remediate', 'verify', 'report']
      : isBug
        ? ['explore', 'fix', 'review']
        : ['explore', 'implement', 'review'];
    return {
      goal: g,
      recipe: effRecipe ?? (isAudit ? 'security-audit' : isBug ? 'bugfix' : 'feature-tests'),
      tasks,
      criticalPath,
      totalLowPct,
      totalHighPct,
      warnings,
      weeklyRemainingAfterPct: Math.max(0, weeklyRemaining - (totalLowPct + totalHighPct) / 2),
    };
  }

  async confirmPlan(plan: PlanPreviewUi): Promise<void> {
    const threadId = this.nextId('thr');
    const made: UiTask[] = [];
    for (const pt of plan.tasks) {
      const id = this.nextId('tsk');
      const task: UiTask = {
        id,
        projectId: this.snapshot.activeProjectId,
        threadId,
        title: pt.title,
        prompt: `${pt.title} — ${plan.goal}`,
        role: pt.role,
        status: 'pending',
        provider: pt.provider,
        model: pt.model,
        effort: (pt.effort as 'low' | 'medium' | 'high') ?? 'medium',
        tier: (pt.tier as 'micro' | 'low' | 'medium' | 'high') ?? 'medium',
        progress: 0,
        currentAction: 'Queued — waiting on dependencies',
        tokens: 0,
        costPct: 0,
        elapsedMs: 0,
        deps: pt.deps.map((d) => `${threadId}:${d}`),
        claimedFiles: pt.claimedFiles,
        facts: [],
        startedAt: Date.now(),
      };
      made.push(task);
    }
    // Remap local plan ids to generated task ids.
    const idMap = new Map<string, string>();
    plan.tasks.forEach((pt, i) => idMap.set(pt.id, made[i].id));
    for (const task of made) {
      task.deps = task.deps.map((d) => idMap.get(d.split(':')[1]) ?? d);
      this.snapshot.tasks.push(task);
      this.addDecisionForTask(task, plan.goal, this.snapshot.settings.mode, false);
    }
    this.snapshot.threads.unshift({
      id: threadId,
      projectId: this.snapshot.activeProjectId,
      title: plan.goal.length > 52 ? `${plan.goal.slice(0, 49)}…` : plan.goal,
      status: 'running',
      provider: made[0]?.provider ?? 'codex',
      model: made[0]?.model ?? 'runtime-deep',
      updatedAt: Date.now(),
      taskCount: made.length,
    });
    this.notify(`Swarm plan confirmed — ${made.length} tasks queued`, 'success');
    // Start root tasks immediately; tick will cascade dependencies.
    for (const t of made) {
      if (t.deps.length === 0) {
        t.status = 'running';
        t.progress = 0.05;
        t.currentAction = 'Planning and reading context';
      }
    }
    this.tickOnce();
    this.emit();
  }

  async decideApproval(id: string, decision: 'allow' | 'deny' | 'session'): Promise<void> {
    const apr = this.snapshot.approvals.find((a) => a.id === id);
    if (!apr || apr.status !== 'pending') return;
    apr.status = decision === 'allow' ? 'allowed' : decision === 'deny' ? 'denied' : 'session';
    const task = this.snapshot.tasks.find((t) => t.id === apr.taskId);
    if (task) {
      if (decision === 'deny') {
        task.status = 'failed';
        task.error = `Approval denied: ${apr.summary}`;
        task.currentAction = 'Stopped — approval denied';
        const dec = this.snapshot.decisions.find((d) => d.taskId === task.id);
        if (dec) dec.outcome = 'failed';
        this.notify(`Approval denied: ${apr.summary}`, 'warning');
      } else {
        task.status = 'running';
        task.approvalId = undefined;
        task.progress = Math.min(0.95, task.progress + 0.05);
        task.currentAction = decision === 'session' ? 'Approved for session — continuing' : 'Approved — continuing';
        task.error = undefined;
        this.notify(decision === 'session' ? `Allowed for session: ${apr.summary}` : `Approval granted: ${apr.summary}`, 'success');
      }
    }
    this.syncTimer();
    this.emit();
  }

  async pauseTask(id: string): Promise<void> {
    const t = this.snapshot.tasks.find((x) => x.id === id);
    if (!t || (t.status !== 'running' && t.status !== 'pending')) return;
    t.status = 'paused';
    t.currentAction = 'Paused by user';
    this.notify(`Task paused: ${t.title}`, 'info');
    this.syncTimer();
    this.emit();
  }

  async resumeTask(id: string): Promise<void> {
    const t = this.snapshot.tasks.find((x) => x.id === id);
    if (!t || t.status !== 'paused') return;
    const depsDone = t.deps.every((d) => this.snapshot.tasks.find((x) => x.id === d)?.status === 'done');
    t.status = depsDone ? 'running' : 'pending';
    t.currentAction = depsDone ? 'Resuming from checkpoint' : 'Queued — waiting on dependencies';
    this.notify(`Task resumed: ${t.title}`, 'info');
    this.syncTimer();
    this.emit();
  }

  async stopTask(id: string): Promise<void> {
    const t = this.snapshot.tasks.find((x) => x.id === id);
    if (!t || ['done', 'cancelled', 'failed'].includes(t.status)) return;
    t.status = 'cancelled';
    t.error = 'Stopped by user';
    t.currentAction = 'Stopped by user';
    this.notify(`Task stopped: ${t.title}`, 'warning');
    this.syncTimer();
    this.emit();
  }

  async retryTask(id: string, otherModel = false): Promise<void> {
    const t = this.snapshot.tasks.find((x) => x.id === id);
    if (!t) return;
    if (otherModel) {
      const alt = t.model === 'runtime-deep' ? 'runtime-fast' : 'runtime-deep';
      t.model = alt;
      t.provider = 'codex';
      const tf = tierForModel(t.model, t.effort);
      t.tier = tf.tier;
      t.effort = tf.effort;
    }
    t.status = t.deps.every((d) => this.snapshot.tasks.find((x) => x.id === d)?.status === 'done') ? 'running' : 'pending';
    t.progress = t.status === 'running' ? 0.05 : 0;
    t.tokens = 0;
    t.costPct = 0;
    t.elapsedMs = 0;
    t.error = undefined;
    t.currentAction = 'Retrying with updated context';
    t.startedAt = Date.now();
    const dec = this.snapshot.decisions.find((d) => d.taskId === t.id);
    if (dec) {
      dec.provider = t.provider;
      dec.model = t.model;
      dec.effort = t.effort;
      dec.tier = t.tier;
      dec.outcome = 'pending';
      dec.reason = `retry: switched to ${t.provider}/${t.model} (${t.tier}, effort ${t.effort})`;
      dec.wrong = false;
    } else {
      this.addDecisionForTask(t, t.prompt, this.snapshot.settings.mode, false);
    }
    this.notify(`Retrying ${t.title} on ${t.model}`, 'info');
    this.syncTimer();
    this.emit();
  }

  async switchTaskModel(id: string, model: string, provider = 'codex'): Promise<void> {
    const t = this.snapshot.tasks.find((x) => x.id === id);
    if (!t) return;
    t.provider = provider;
    t.model = model;
    const tf = tierForModel(model, t.effort);
    t.tier = tf.tier;
    t.effort = tf.effort;
    t.pinned = true;
    this.notify(`Model switched to ${model}`, 'info');
    this.emit();
  }

  async rollbackTask(id: string): Promise<void> {
    const t = this.snapshot.tasks.find((x) => x.id === id);
    if (!t) return;
    t.status = 'paused';
    t.progress = 0;
    t.tokens = 0;
    t.costPct = 0;
    t.error = undefined;
    t.currentAction = 'Rolled back to snapshot refs/hive/snapshots/snp_demo';
    this.notify(`Task rolled back to its snapshot: ${t.title}`, 'info');
    this.syncTimer();
    this.emit();
  }

  async stopSwarm(): Promise<void> {
    for (const t of this.snapshot.tasks) {
      if (t.status === 'running' || t.status === 'pending' || t.status === 'waiting_approval' || t.status === 'paused') {
        t.status = 'cancelled';
        t.error = 'Stopped by user';
        t.currentAction = 'Stopped by user';
      }
    }
    for (const a of this.snapshot.approvals) {
      if (a.status === 'pending') a.status = 'denied';
    }
    this.notify('Swarm stopped — running tasks cancelled, snapshots kept for rollback', 'warning');
    this.stopTimer();
    this.emit();
  }

  async markDecisionWrong(id: string, wrong: boolean): Promise<void> {
    const dec = this.snapshot.decisions.find((d) => d.id === id);
    if (!dec) return;
    dec.wrong = wrong;
    this.notify(wrong ? `Decision ${id} flagged as wrong — feedback stored for bandit cells` : `Wrong flag removed from ${id}`, 'info');
    this.emit();
  }

  async updateSettings(patch: Partial<SettingsUi>): Promise<void> {
    this.snapshot.settings = {
      ...this.snapshot.settings,
      ...patch,
      roles: { ...this.snapshot.settings.roles, ...(patch.roles ?? {}) },
      commandPolicy: { ...this.snapshot.settings.commandPolicy, ...(patch.commandPolicy ?? {}) },
      hooks: { ...this.snapshot.settings.hooks, ...(patch.hooks ?? {}) },
    };
    this.notify('Settings saved locally and audited', 'success');
    this.emit();
  }

  async confirmMemory(id: string): Promise<void> {
    const fact = this.snapshot.memory.find((m) => m.id === id);
    if (!fact) return;
    fact.confirmed = true;
    this.snapshot.blackboard = [fact.text, ...this.snapshot.blackboard].slice(0, 12);
    this.notify(`Confirmed project memory: ${fact.text}`, 'success');
    this.emit();
  }

  async runDoctor(): Promise<void> {
    const doctor = defaultDoctor();
    const connected = this.snapshot.providers.filter((p) => p.connected).length;
    doctor.checks = [
      {
        name: 'config',
        status: 'ok',
        detail: `profile=${this.snapshot.settings.securityProfile} network=${this.snapshot.settings.networkPolicy} mode=${this.snapshot.settings.mode}`,
      },
      {
        name: 'bridge',
        status: isTauriRuntime() ? 'ok' : 'warn',
        detail: isTauriRuntime() ? 'desktop bridge available' : 'browser preview: CLI checks need the desktop app',
      },
      {
        name: 'providers',
        status: this.snapshot.providers.length === 0 ? 'warn' : connected > 0 ? 'ok' : 'warn',
        detail: this.snapshot.providers.length === 0 ? 'provider catalog not loaded' : `${connected} connected of ${this.snapshot.providers.length} in catalog`,
      },
    ];
    doctor.status = doctor.checks.some((c) => c.status === 'fail') ? 'fail' : doctor.checks.some((c) => c.status === 'warn') ? 'degraded' : 'ok';
    doctor.versions = { ...doctor.versions, hive: this.snapshot.doctor.versions.hive };
    doctor.paths = { ...doctor.paths };
    doctor.metrics = { ...this.snapshot.doctor.metrics };
    this.snapshot.doctor = doctor;
    this.notify('Doctor checks completed (preview)', doctor.status === 'ok' ? 'success' : 'warning');
    this.emit();
  }

  async resetDemo(): Promise<void> {
    this.stopTimer();
    this.snapshot = createInitialSnapshot(Date.now());
    this.notify('Workspace data reloaded', 'info');
    this.syncTimer();
    this.emit();
  }

  async refreshProviders(): Promise<void> {
    // Browser preview has no CLI catalog; the desktop bridge loads it from core.
  }

  async refreshFromCore(): Promise<void> {
    // Browser preview has no core; the desktop bridge overrides this.
  }

  private ensureProviderModels(providerId: string): ProviderModelUi[] {
    let models = this.providerModels.get(providerId);
    if (!models) {
      models = [
        {
          id: `${providerId}-fast`,
          provider: providerId,
          displayName: 'Fast',
          defaultEffort: 'low',
          supportedEfforts: ['low', 'medium'],
          contextWindow: 128000,
          supportsTools: true,
          supportsVision: false,
          costClass: 'subscription',
          enabled: true,
        },
        {
          id: `${providerId}-deep`,
          provider: providerId,
          displayName: 'Deep',
          defaultEffort: 'medium',
          supportedEfforts: ['low', 'medium', 'high'],
          contextWindow: 200000,
          supportsTools: true,
          supportsVision: true,
          costClass: 'subscription',
          enabled: true,
        },
      ];
      this.providerModels.set(providerId, models);
    }
    return models;
  }

  protected updateCachedModelEnabled(providerId: string, modelId: string, enabled: boolean): void {
    const model = this.providerModels.get(providerId)?.find((m) => m.id === modelId);
    if (model) model.enabled = enabled;
  }

  async listProviderModels(providerId: string): Promise<ProviderModelsResultUi> {
    if (!providerId) return { provider: '', models: [], error: 'Provider id is empty.' };
    return { provider: providerId, models: clone(this.ensureProviderModels(providerId)), error: null };
  }

  async setModelEnabled(providerId: string, modelId: string, enabled: boolean): Promise<{ provider: string; model: string; enabled: boolean }> {
    const models = providerId ? this.ensureProviderModels(providerId) : [];
    const model = models.find((m) => m.id === modelId);
    if (!model) throw new Error(`Unknown model ${modelId} for ${providerId}`);
    model.enabled = enabled;
    return { provider: providerId, model: modelId, enabled: model.enabled };
  }

  async connectProvider(providerId: string, modeId: string, secret?: string): Promise<void> {
    const provider = this.snapshot.providers.find((p) => p.id === providerId);
    const mode = provider?.modes.find((m) => m.id === modeId);
    if (!provider || !mode) return;
    const needsSecret = mode.transport.toLowerCase().includes('api') || Boolean(mode.credentialKey);
    if (needsSecret) {
      if (!secret) {
        this.notify(`${provider.name}: API key required`, 'warning');
        this.emit();
        return;
      }
      mode.connected = true;
      mode.authenticated = true;
    } else if (!mode.installed) {
      this.notify(`${provider.name}: ${mode.label} is not installed`, 'warning');
      this.emit();
      return;
    } else {
      mode.connected = true;
      if (mode.authenticated !== null) mode.authenticated = true;
    }
    provider.connected = provider.modes.some((m) => m.connected);
    provider.installed = provider.modes.some((m) => m.installed);
    this.notify(`${provider.name}: ${mode.label} connected`, 'success');
    this.emit();
  }

  async disconnectProvider(providerId: string, modeId: string): Promise<void> {
    const provider = this.snapshot.providers.find((p) => p.id === providerId);
    const mode = provider?.modes.find((m) => m.id === modeId);
    if (!provider || !mode) return;
    mode.connected = false;
    mode.authenticated = false;
    provider.connected = provider.modes.some((m) => m.connected);
    this.notify(`${provider.name}: ${mode.label} disconnected`, 'info');
    this.emit();
  }

  async openUrl(_url: string): Promise<void> {
    // Browser preview cannot open external URLs through the desktop shell.
  }

  async checkUpdate(): Promise<void> {
    const current = this.snapshot.doctor.versions.hive || '0.1.1';
    this.snapshot.update = {
      current,
      latest: null,
      updateAvailable: false,
      releaseUrl: null,
      releaseName: null,
      publishedAt: null,
      notes: null,
      assetName: null,
      assetUrl: null,
      checksumUrl: null,
      checkedAt: new Date().toISOString(),
      error: 'GitHub update check requires the desktop app',
    };
    this.notify('GitHub update check requires the desktop app', 'warning');
    this.emit();
  }

  async installUpdate(): Promise<void> {
    if (this.snapshot.update) {
      this.snapshot.update = { ...this.snapshot.update, error: 'Update install requires the desktop app' };
    }
    this.notify('Update install requires the desktop app', 'warning');
    this.emit();
  }

  async openSuggestion(): Promise<void> {
    this.notify('GitHub feature requests require the desktop app', 'warning');
    this.emit();
  }
}

/** Desktop shell bridge: talks to the real hive core through Tauri invoke. */
export class TauriBridge extends MockBridge {
  private lastCliError: string | null = null;

  private async invokeCli(args: string[]): Promise<any | null> {
    if (typeof window === 'undefined' || !(window as any).__TAURI_INTERNALS__) return null;
    try {
      const { invoke } = await import('@tauri-apps/api/core');
      const out = await invoke<string>('hive_cli', { args });
      this.lastCliError = null;
      return out ? JSON.parse(out) : null;
    } catch (err) {
      this.lastCliError = err instanceof Error ? err.message : String(err);
      return null;
    }
  }

  private async invokeTauri<T>(command: string, args: Record<string, unknown>): Promise<T> {
    const { invoke } = await import('@tauri-apps/api/core');
    return invoke<T>(command, args);
  }

  override subscribe(listener: (snap: UiSnapshot) => void): Unsubscribe {
    const unsub = super.subscribe(listener);
    void this.refreshFromCore();
    return unsub;
  }

  private applyDoctor(current: UiSnapshot['doctor'], real: any): UiSnapshot['doctor'] {
    if (!real || !Array.isArray(real.checks)) return current;
    return {
      ...current,
      status: real.status === 'ok' || real.status === 'fail' ? real.status : 'degraded',
      checks: real.checks.map((c: any) => ({
        name: String(c.name),
        status: c.status === 'ok' ? 'ok' : c.status === 'warn' ? 'warn' : 'fail',
        detail: String(c.detail ?? ''),
      })),
      versions: {
        hive: String(real.versions?.hive ?? real.hiveVersion ?? current.versions.hive),
        protocol: String(real.versions?.protocol ?? current.versions.protocol),
        codex: String(real.versions?.codex ?? current.versions.codex),
        git: String(real.versions?.git ?? current.versions.git),
        node: String(real.versions?.node ?? current.versions.node),
      },
      paths: {
        ...current.paths,
        ...(real.paths ?? {}),
        dataDir: String(real.dataDir ?? real.paths?.dataDir ?? current.paths.dataDir),
        dbPath: String(real.dbPath ?? real.paths?.dbPath ?? current.paths.dbPath),
        configPath: String(real.configPath ?? real.paths?.configPath ?? current.paths.configPath),
      },
      auditOk: Boolean(real.auditOk ?? current.auditOk),
    };
  }

  override async refreshFromCore(): Promise<void> {
    if (!isTauriRuntime()) return;
    const [uiSnapshot, doctor, catalog] = await Promise.all([
      this.invokeCli(['ui', 'snapshot', '--json']),
      this.invokeCli(['doctor', '--json']),
      this.invokeCli(['providers', 'catalog', '--json']),
    ]);
    let changed = false;
    if (uiSnapshot && typeof uiSnapshot === 'object' && !Array.isArray(uiSnapshot)) {
      this.snapshot = {
        ...this.snapshot,
        ...uiSnapshot,
        providers: Array.isArray(uiSnapshot.providers) ? uiSnapshot.providers : this.snapshot.providers,
        update: uiSnapshot.update ?? this.snapshot.update,
      };
      changed = true;
    }
    if (doctor && Array.isArray(doctor.checks)) {
      this.snapshot.doctor = this.applyDoctor(this.snapshot.doctor, doctor);
      changed = true;
    }
    if (Array.isArray(catalog)) {
      this.snapshot.providers = catalog as ProviderCatalogEntryUi[];
      changed = true;
    } else if (this.lastCliError) {
      const message = `hive core unavailable: ${this.lastCliError}`;
      if (this.snapshot.notifications[0]?.message !== message) {
        this.notify(message, 'error');
        this.emit();
      }
    }
    if (changed) this.emit();
  }

  override async refreshProviders(): Promise<void> {
    if (!isTauriRuntime()) {
      this.notify('Provider catalog requires the desktop app', 'warning');
      this.emit();
      return;
    }
    const catalog = await this.invokeCli(['providers', 'catalog', '--json']);
    if (Array.isArray(catalog)) {
      this.snapshot.providers = catalog as ProviderCatalogEntryUi[];
      this.emit();
    } else {
      const message = this.lastCliError ? `Could not load provider catalog: ${this.lastCliError}` : 'Could not load provider catalog from hive core (build hive or set HIVE_BIN).';
      this.notify(message, 'error');
      this.emit();
      throw new Error(message);
    }
  }

  override async listProviderModels(providerId: string): Promise<ProviderModelsResultUi> {
    if (!isTauriRuntime()) return super.listProviderModels(providerId);
    const result = await this.invokeCli(['providers', 'models', '--provider', providerId, '--json']);
    if (result && typeof result === 'object' && Array.isArray(result.models)) {
      return {
        provider: String(result.provider ?? providerId),
        models: result.models as ProviderModelUi[],
        error: result.error == null ? null : String(result.error),
      };
    }
    return { provider: providerId, models: [], error: this.lastCliError ?? 'Could not load the model pool from hive.' };
  }

  override async setModelEnabled(providerId: string, modelId: string, enabled: boolean): Promise<{ provider: string; model: string; enabled: boolean }> {
    if (!isTauriRuntime()) return super.setModelEnabled(providerId, modelId, enabled);
    const result = await this.invokeCli(['providers', 'model', providerId, modelId, enabled ? 'enable' : 'disable', '--json']);
    if (result && typeof result === 'object' && typeof result.enabled === 'boolean') {
      const normalized = {
        provider: String(result.provider ?? providerId),
        model: String(result.model ?? modelId),
        enabled: Boolean(result.enabled),
      };
      this.updateCachedModelEnabled(normalized.provider, normalized.model, normalized.enabled);
      return normalized;
    }
    throw new Error(this.lastCliError ?? 'Could not update model preference.');
  }

  override async connectProvider(providerId: string, modeId: string, secret?: string): Promise<void> {
    if (!isTauriRuntime()) return super.connectProvider(providerId, modeId, secret);
    try {
      const out = await this.invokeTauri<string>('hive_provider_connect', { provider: providerId, mode: modeId, secret: secret ?? '' });
      let message = `Connected ${providerId} / ${modeId}`;
      try {
        const parsed = out ? JSON.parse(out) : null;
        if (parsed?.message) message = String(parsed.message);
      } catch {
        /* stdout is not always JSON */
      }
      this.notify(message, 'success');
      await this.refreshProviders();
      await this.refreshFromCore();
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      this.notify(message, 'error');
      this.emit();
      throw err;
    }
  }

  override async disconnectProvider(providerId: string, modeId: string): Promise<void> {
    if (!isTauriRuntime()) return super.disconnectProvider(providerId, modeId);
    try {
      await this.invokeTauri<string>('hive_provider_disconnect', { provider: providerId, mode: modeId });
      this.notify(`Disconnected ${providerId} / ${modeId}`, 'info');
      await this.refreshProviders();
      await this.refreshFromCore();
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      this.notify(message, 'error');
      this.emit();
      throw err;
    }
  }

  override async openUrl(url: string): Promise<void> {
    if (!/^https:\/\//i.test(url)) {
      this.notify('Only https links can be opened', 'warning');
      this.emit();
      return;
    }
    try {
      await this.invokeTauri<void>('hive_open_url', { url });
    } catch (err) {
      this.notify(err instanceof Error ? err.message : String(err), 'error');
      this.emit();
    }
  }

  override async checkUpdate(): Promise<void> {
    if (!isTauriRuntime()) return super.checkUpdate();
    const result = await this.invokeCli(['update', '--check', '--json']);
    if (result && typeof result === 'object') {
      this.snapshot.update = result as UpdateCheckUi;
      this.notify(result.error ? String(result.error) : result.updateAvailable ? `Update available: ${result.latest}` : 'HiveRoute is up to date', result.error ? 'warning' : 'success');
    } else {
      this.notify('Update check failed', 'error');
    }
    this.emit();
  }

  override async installUpdate(): Promise<void> {
    if (!isTauriRuntime()) return super.installUpdate();
    const result = (await this.invokeCli(['update', '--install', '--json'])) as InstallUpdateUi | null;
    if (result) {
      const suffix = result.restartRequired ? ' Restart required.' : '';
      const message = `${result.error ?? result.message}${suffix}`.trim();
      this.notify(message, result.error ? 'error' : 'success');
      if (this.snapshot.update) {
        this.snapshot.update = {
          ...this.snapshot.update,
          updateAvailable: result.error ? this.snapshot.update.updateAvailable : false,
          notes: message,
          error: result.error,
        };
      }
      await this.refreshFromCore();
    } else {
      this.notify('Update install failed', 'error');
    }
    this.emit();
  }

  override async openSuggestion(): Promise<void> {
    if (!isTauriRuntime()) return super.openSuggestion();
    const result = await this.invokeCli(['suggest', '--open', '--json']);
    if (result?.opened) this.notify(`Opened feature request: ${result.url}`, 'success');
    else this.notify(result?.url ? `Feature request URL: ${result.url}` : 'Could not open the feature request page', result?.url ? 'info' : 'error');
    this.emit();
  }

  override async runDoctor(): Promise<void> {
    const real = await this.invokeCli(['doctor', '--json']);
    if (real && Array.isArray(real.checks)) {
      this.snapshot.doctor = this.applyDoctor(this.snapshot.doctor, real);
      const status = this.snapshot.doctor.status;
      this.notify(status === 'ok' ? 'Doctor checks completed via hive core' : `Doctor via hive core: ${status}`, status === 'ok' ? 'success' : 'warning');
      await this.refreshProviders();
      this.emit();
      return;
    }
    this.notify('Doctor checks require the desktop app', 'warning');
    this.emit();
  }

  override async submitTask(goal: string, options: RunOptionsUi): Promise<void> {
    {
      const provider = options.providerPin ?? 'auto';
      const args = ['run', '--provider', provider, '--no-verify', '--ci', '--json'];
      if (options.mode) args.push('--mode', options.mode);
      if (options.modelPin) args.push('--model', options.modelPin);
      args.push(goal);
      const report = await this.invokeCli(args);
      if (report && report.ok) {
        const threadId = String(report.thread?.id ?? 'thr_cli');
        const turn = report.turns?.[0]?.turn ?? {};
        const task: UiTask = {
          id: String(report.task?.id ?? this.nextId('tsk')),
          projectId: this.snapshot.activeProjectId,
          threadId,
          title: goal.length > 52 ? `${goal.slice(0, 49)}…` : goal,
          prompt: goal,
          role: 'coder',
          status: 'done',
          provider: String(turn.provider ?? 'auto'),
          model: String(turn.model ?? 'auto'),
          effort: (turn.effort as 'low' | 'medium' | 'high') ?? 'medium',
          tier: (turn.tier as 'micro' | 'low' | 'medium' | 'high') ?? 'medium',
          progress: 1,
          currentAction: 'Completed via hive core',
          tokens: Number(turn.tokens ?? 0),
          costPct: Number(turn.cost_pct ?? 0),
          elapsedMs: Number(turn.duration_ms ?? 0),
          deps: [],
          claimedFiles: [],
          facts: [String(report.finalResponse ?? '').slice(0, 140)],
          startedAt: Date.now(),
        };
        this.snapshot.tasks.push(task);
        this.snapshot.threads.unshift({
          id: threadId,
          projectId: this.snapshot.activeProjectId,
          title: task.title,
          status: 'done',
          provider: task.provider,
          model: task.model,
          updatedAt: Date.now(),
          taskCount: 1,
        });
        const decision = report.turns?.[0]?.decision;
        if (decision) {
          this.snapshot.decisions.unshift({
            id: this.nextId('dec'),
            turnId: String(turn.id ?? ''),
            taskId: task.id,
            goal,
            provider: String(decision.provider ?? task.provider),
            model: String(decision.model ?? task.model),
            effort: String(decision.effort ?? task.effort),
            tier: String(decision.tier ?? task.tier),
            reason: String(decision.reason ?? ''),
            confidence: Number(decision.confidence ?? 0.8),
            estLowPct: Number(decision.estCost?.lowPct ?? 2),
            estExpectedPct: Number(decision.estCost?.expectedPct ?? 3),
            estHighPct: Number(decision.estCost?.highPct ?? 5),
            alternatives: (decision.alternatives ?? []).map((a: any) => ({ provider: a.provider, model: a.model, tier: a.tier, score: a.score, estCostPct: a.estCostPct })),
            rules: (decision.trace?.rules ?? []).map((r: any) => ({ rule: r.rule, detail: r.detail })),
            candidates: (decision.trace?.candidates ?? []).map((c: any) => ({ provider: c.provider, model: c.model, tier: c.tier, eligible: Boolean(c.eligible), score: Number(c.finalScore ?? 0), rejectedReason: c.rejectedReason ?? undefined })),
            limits: {
              pressure: Number(decision.trace?.limitPressure ?? 0),
              tightestRemainingPct: Number(decision.trace?.tightestRemainingPct ?? 100),
              weeklyRemainingPct: decision.trace?.weeklyRemainingPct ?? undefined,
              reserveActive: Boolean(decision.trace?.reserveActive),
              critical: Boolean(decision.trace?.critical),
              hardStop: Boolean(decision.trace?.hardStop),
            },
            bandit: { fired: Boolean(decision.trace?.bandit?.fired), reason: String(decision.trace?.bandit?.reason ?? '') },
            outcome: 'success',
            wrong: false,
            createdAt: Date.now(),
            durationMs: task.elapsedMs,
          });
        }
        this.notify(`Task completed by hive core (${task.provider}/${task.model})`, 'success');
        await this.refreshFromCore();
        this.emit();
        return;
      }
    }
    this.notify('Task could not be started by hive core', 'error');
    this.emit();
  }
}

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && Boolean((window as any).__TAURI_INTERNALS__);
}

let testBridge: HiveBridge | null = null;

/** Test-only injection point: the next `createBridge()` call consumes this bridge. */
export function setBridgeForTests(b: HiveBridge | null): void {
  testBridge = b;
}

export function createBridge(): HiveBridge {
  if (testBridge) {
    const injected = testBridge;
    testBridge = null;
    return injected;
  }
  return isTauriRuntime() ? new TauriBridge() : new MockBridge();
}

export function applyApprovalGroup(approvals: ApprovalItem[]): Map<string, ApprovalItem[]> {
  const groups = new Map<string, ApprovalItem[]>();
  for (const a of approvals.filter((x) => x.status === 'pending')) {
    const key = a.groupKey || a.summary;
    groups.set(key, [...(groups.get(key) ?? []), a]);
  }
  return groups;
}
