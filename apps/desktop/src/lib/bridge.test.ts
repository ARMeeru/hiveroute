import { afterEach, describe, expect, it } from 'vitest';
import { MockBridge } from './bridge';
import { createDemoSnapshot } from '../test/fixtures';
import type { RunOptionsUi } from './types';

function opts(over: Partial<RunOptionsUi> = {}): RunOptionsUi {
  return { mode: 'balanced', ...over };
}

function runUntilIdle(bridge: MockBridge, max = 80) {
  for (let i = 0; i < max; i++) {
    const hasRunning = bridge.getSnapshot().tasks.some((t) => t.status === 'running');
    if (!hasRunning) break;
    bridge.tickOnce();
  }
}

describe('MockBridge', () => {
  let bridge: MockBridge;
  afterEach(() => bridge?.dispose());

  it('starts from a clean production snapshot with no demo data', () => {
    bridge = new MockBridge();
    const snap = bridge.getSnapshot();
    expect(snap.projects).toEqual([]);
    expect(snap.tasks).toEqual([]);
    expect(snap.threads).toEqual([]);
    expect(snap.approvals).toEqual([]);
    expect(snap.decisions).toEqual([]);
    expect(snap.providers).toEqual([]);
    expect(snap.update).toBeNull();
    expect(snap.stats.rows).toEqual([]);
    expect(snap.doctor.checks).toEqual([]);
    expect(snap.settings.roles.coder.provider).toBe('auto');
    expect(snap.settings.mcpServers).toEqual([]);
  });

  it('previews generic, bugfix and security plans with ranges and warnings', async () => {
    bridge = new MockBridge();
    const feature = await bridge.previewPlan('Add CSV export with tests', 'feature-tests');
    expect(feature.tasks.length).toBe(5);
    expect(feature.tasks.map((t) => t.id)).toEqual(['explore', 'implement', 'tests', 'docs', 'review']);
    expect(feature.totalLowPct).toBeGreaterThan(0);
    expect(feature.totalHighPct).toBeGreaterThan(feature.totalLowPct);
    expect(feature.criticalPath).toContain('implement');
    expect(feature.warnings.some((w) => w.includes('Paid API'))).toBe(true);
    expect(feature.weeklyRemainingAfterPct).toBeGreaterThan(0);

    const bug = await bridge.previewPlan('Fix failing parser test', 'auto');
    expect(bug.recipe).toBe('bugfix');
    expect(bug.tasks.length).toBe(4);
    const audit = await bridge.previewPlan('Security audit', 'auto');
    expect(audit.recipe).toBe('security-audit');
    expect(audit.tasks.some((t) => t.role === 'explorer')).toBe(true);
  });

  it('submits a task with route explanation and pinned model, and notifies', async () => {
    bridge = new MockBridge();
    let last: any = null;
    const unsub = bridge.subscribe((s) => (last = s));
    await bridge.submitTask('Add CSV export endpoint', opts());
    let snap = bridge.getSnapshot();
    const task = snap.tasks[snap.tasks.length - 1];
    expect(task.status).toBe('running');
    expect(task.role).toBe('coder');
    expect(snap.decisions[0].taskId).toBe(task.id);
    expect(snap.decisions[0].outcome).toBe('pending');
    expect(snap.notifications[0].message).toContain('New task queued');
    expect(last.tasks.length).toBe(snap.tasks.length);

    await bridge.submitTask('Pinned task', opts({ modelPin: 'runtime-fast', effortPin: 'high', providerPin: 'codex' }));
    snap = bridge.getSnapshot();
    const pinned = snap.tasks[snap.tasks.length - 1];
    expect(pinned.model).toBe('runtime-fast');
    expect(pinned.effort).toBe('high');
    expect(pinned.pinned).toBe(true);
    expect(snap.decisions[0].reason).toContain('manual pin');

    // Attachments force the vision-capable model and add an artifact + warning.
    await bridge.submitTask('Describe this screenshot', opts({ attachments: [{ id: 'a1', name: 'secret-key.png', sizeBytes: 2048, warning: 'Possible secret in filename' }] }));
    snap = bridge.getSnapshot();
    const vision = snap.tasks[snap.tasks.length - 1];
    expect(vision.model).toBe('runtime-deep');
    expect(snap.artifacts[0].name).toBe('secret-key.png');
    expect(snap.notifications[0].tone).toBe('warning');
    unsub();
    bridge.dispose();
  });

  it('runs confirmed plans in dependency order with claims respected and completes', async () => {
    bridge = new MockBridge({ ...new MockBridge().getSnapshot(), tasks: [], threads: [], approvals: [], decisions: [], notifications: [] });
    const plan = await bridge.previewPlan('Add CSV export with tests', 'feature-tests');
    await bridge.confirmPlan(plan);
    let snap = bridge.getSnapshot();
    expect(snap.tasks.length).toBe(5);
    // Root explore starts; dependent tasks stay pending until deps are done.
    const explore = snap.tasks.find((t) => t.title === 'Explore project context')!;
    const impl = snap.tasks.find((t) => t.title === 'Implement the change')!;
    expect(explore.status).toBe('running');
    expect(impl.status).toBe('pending');
    expect(impl.deps).toContain(explore.id);
    runUntilIdle(bridge);
    snap = bridge.getSnapshot();
    expect(snap.tasks.every((t) => t.status === 'done')).toBe(true);
    expect(snap.decisions.filter((d) => d.outcome === 'success').length).toBe(5);
    expect(snap.blackboard.length).toBeGreaterThan(0);
    bridge.dispose();
  });

  it('handles approvals: allow resumes, deny fails, session marks granted', async () => {
    bridge = new MockBridge(createDemoSnapshot());
    expect(bridge.getSnapshot().approvals.filter((a) => a.status === 'pending').length).toBe(2);
    await bridge.decideApproval('apr_2', 'allow');
    let snap = bridge.getSnapshot();
    expect(snap.approvals.find((a) => a.id === 'apr_2')!.status).toBe('allowed');
    expect(snap.tasks.find((t) => t.id === 'tsk_impl')!.status).toBe('running');
    expect(snap.notifications[0].tone).toBe('success');

    await bridge.decideApproval('apr_1', 'deny');
    snap = bridge.getSnapshot();
    expect(snap.approvals.find((a) => a.id === 'apr_1')!.status).toBe('denied');
    const auditTask = snap.tasks.find((t) => t.id === 'tsk_audit')!;
    expect(auditTask.status).toBe('failed');
    expect(auditTask.error).toContain('Approval denied');
    expect(snap.decisions.find((d) => d.taskId === 'tsk_audit')!.outcome).toBe('failed');

    await bridge.resetDemo();
    bridge.dispose();
    bridge = new MockBridge(createDemoSnapshot());
    await bridge.decideApproval('apr_1', 'session');
    expect(bridge.getSnapshot().approvals.find((a) => a.id === 'apr_1')!.status).toBe('session');
    expect(bridge.getSnapshot().notifications[0].message).toContain('Allowed for session');
    // Already decided approval is a no-op.
    const before = JSON.stringify(bridge.getSnapshot());
    await bridge.decideApproval('apr_1', 'deny');
    expect(JSON.stringify(bridge.getSnapshot())).toBe(before);
    bridge.dispose();
  });

  it('supports pause, resume, stop, retry on another model, switch model, rollback and stop swarm', async () => {
    bridge = new MockBridge(createDemoSnapshot());
    await bridge.pauseTask('tsk_impl');
    expect(bridge.getSnapshot().tasks.find((t) => t.id === 'tsk_impl')!.status).toBe('paused');
    await bridge.resumeTask('tsk_impl');
    expect(bridge.getSnapshot().tasks.find((t) => t.id === 'tsk_impl')!.status).toBe('running');
    await bridge.stopTask('tsk_tests');
    expect(bridge.getSnapshot().tasks.find((t) => t.id === 'tsk_tests')!.status).toBe('cancelled');
    await bridge.switchTaskModel('tsk_impl', 'runtime-fast');
    let impl = bridge.getSnapshot().tasks.find((t) => t.id === 'tsk_impl')!;
    expect(impl.model).toBe('runtime-fast');
    expect(impl.tier).toBe('low');
    expect(impl.pinned).toBe(true);
    await bridge.retryTask('tsk_tests', true);
    const retried = bridge.getSnapshot().tasks.find((t) => t.id === 'tsk_tests')!;
    expect(retried.status).toBe('running');
    expect(retried.error).toBeUndefined();
    expect(retried.model).toBe('runtime-deep');
    await bridge.rollbackTask('tsk_impl');
    impl = bridge.getSnapshot().tasks.find((t) => t.id === 'tsk_impl')!;
    expect(impl.status).toBe('paused');
    expect(impl.progress).toBe(0);
    expect(impl.currentAction).toContain('Rolled back');
    await bridge.stopSwarm();
    expect(bridge.getSnapshot().tasks.every((t) => ['cancelled', 'done', 'failed'].includes(t.status))).toBe(true);
    expect(bridge.getSnapshot().tasks.some((t) => t.status === 'cancelled')).toBe(true);
    expect(bridge.getSnapshot().approvals.every((a) => a.status !== 'pending')).toBe(true);
    bridge.dispose();
  });

  it('marks decisions wrong, confirms memory, updates settings, runs doctor, resets to empty', async () => {
    bridge = new MockBridge(createDemoSnapshot());
    expect(bridge.getSnapshot().decisions[2].wrong).toBe(true);
    await bridge.markDecisionWrong('dec_1', true);
    expect(bridge.getSnapshot().decisions.find((d) => d.id === 'dec_1')!.wrong).toBe(true);
    expect(bridge.getSnapshot().notifications[0].message).toContain('flagged as wrong');
    await bridge.markDecisionWrong('dec_1', false);
    expect(bridge.getSnapshot().decisions.find((d) => d.id === 'dec_1')!.wrong).toBe(false);

    expect(bridge.getSnapshot().memory.find((m) => m.id === 'mem_4')!.confirmed).toBe(false);
    await bridge.confirmMemory('mem_4');
    expect(bridge.getSnapshot().memory.find((m) => m.id === 'mem_4')!.confirmed).toBe(true);
    expect(bridge.getSnapshot().blackboard[0]).toContain('src/routes');

    await bridge.updateSettings({
      theme: 'light',
      language: 'ru',
      roles: { ...bridge.getSnapshot().settings.roles, coder: { provider: 'local', model: 'qwen2.5-coder-14b', effort: 'low', permissions: 'read-only' } },
      networkPolicy: 'allowlist',
    });
    const s = bridge.getSnapshot().settings;
    expect(s.theme).toBe('light');
    expect(s.language).toBe('ru');
    expect(s.roles.coder.model).toBe('qwen2.5-coder-14b');
    expect(s.roles.planner.permissions).toBe('read-only');
    expect(s.networkPolicy).toBe('allowlist');
    expect(s.commandPolicy.deny.length).toBeGreaterThan(0);

    await bridge.runDoctor();
    expect(bridge.getSnapshot().doctor.status).toBe('degraded');
    expect(bridge.getSnapshot().notifications[0].message).toContain('Doctor checks completed');

    const before = bridge.getSnapshot().tasks.length;
    await bridge.resetDemo();
    expect(before).toBeGreaterThan(0);
    expect(bridge.getSnapshot().tasks.length).toBe(0);
    expect(bridge.getSnapshot().decisions.length).toBe(0);
    bridge.dispose();
  });

  it('connects and disconnects provider modes and records update/suggestion limits', async () => {
    bridge = new MockBridge(createDemoSnapshot());
    const api = () => bridge.getSnapshot().providers.find((p) => p.id === 'openai-api')!.modes[0];
    expect(api().connected).toBe(false);
    await bridge.connectProvider('openai-api', 'api', 'sk-test');
    expect(api().connected).toBe(true);
    expect(api().authenticated).toBe(true);
    await bridge.disconnectProvider('openai-api', 'api');
    expect(api().connected).toBe(false);

    await bridge.checkUpdate();
    expect(bridge.getSnapshot().update?.error).toContain('desktop app');
    await bridge.installUpdate();
    expect(bridge.getSnapshot().update?.error).toContain('desktop app');
    await bridge.openSuggestion();
    expect(bridge.getSnapshot().notifications[0].message).toContain('desktop app');
    bridge.dispose();
  });
});

describe('MockBridge model pool', () => {
  let bridge: MockBridge;
  afterEach(() => bridge?.dispose());

  it('lists deterministic fast/deep models for a provider with correct types', async () => {
    bridge = new MockBridge();
    const result = await bridge.listProviderModels('opencode');
    expect(result.provider).toBe('opencode');
    expect(result.error).toBeNull();
    expect(result.models.map((m) => m.id)).toEqual(['opencode-fast', 'opencode-deep']);
    expect(result.models.map((m) => m.displayName)).toEqual(['Fast', 'Deep']);
    expect(result.models.every((m) => m.provider === 'opencode')).toBe(true);
    expect(result.models.every((m) => m.enabled)).toBe(true);

    const [fast, deep] = result.models;
    expect(fast).toMatchObject({
      defaultEffort: 'low',
      supportedEfforts: ['low', 'medium'],
      contextWindow: 128000,
      supportsTools: true,
      supportsVision: false,
      costClass: 'subscription',
    });
    expect(deep).toMatchObject({
      defaultEffort: 'medium',
      supportedEfforts: ['low', 'medium', 'high'],
      contextWindow: 200000,
      supportsTools: true,
      supportsVision: true,
      costClass: 'subscription',
    });
    expect(typeof fast.id).toBe('string');
    expect(typeof fast.contextWindow).toBe('number');
    expect(typeof fast.supportsTools).toBe('boolean');
    expect(typeof fast.supportsVision).toBe('boolean');
    expect(Array.isArray(fast.supportedEfforts)).toBe(true);

    // Returned models are copies: mutating them must not touch the internal catalog.
    result.models[0].enabled = false;
    expect((await bridge.listProviderModels('opencode')).models[0].enabled).toBe(true);
  });

  it('toggles a single model, reflects it on the next list, and re-enables it', async () => {
    bridge = new MockBridge();
    const toggled = await bridge.setModelEnabled('opencode', 'opencode-fast', false);
    expect(toggled).toEqual({ provider: 'opencode', model: 'opencode-fast', enabled: false });
    let models = (await bridge.listProviderModels('opencode')).models;
    expect(models.find((m) => m.id === 'opencode-fast')!.enabled).toBe(false);
    expect(models.find((m) => m.id === 'opencode-deep')!.enabled).toBe(true);

    const reenabled = await bridge.setModelEnabled('opencode', 'opencode-fast', true);
    expect(reenabled.enabled).toBe(true);
    models = (await bridge.listProviderModels('opencode')).models;
    expect(models.find((m) => m.id === 'opencode-fast')!.enabled).toBe(true);
  });

  it('rejects unknown models, reports an empty provider id, and keeps the production snapshot empty', async () => {
    bridge = new MockBridge();
    await expect(bridge.setModelEnabled('opencode', 'nope', true)).rejects.toThrow('Unknown model nope for opencode');

    const empty = await bridge.listProviderModels('');
    expect(empty).toEqual({ provider: '', models: [], error: 'Provider id is empty.' });

    // Lazily generated model pools must not leak demo providers into the snapshot.
    await bridge.listProviderModels('opencode');
    expect(bridge.getSnapshot().providers).toEqual([]);
  });
});

