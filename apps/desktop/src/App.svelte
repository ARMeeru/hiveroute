<script lang="ts">
  import { onMount, onDestroy, tick } from 'svelte';
  import { get } from 'svelte/store';
  import { applyTheme, loadTheme, prefersDark, resolvedTheme, setTheme, systemPrefersDark, theme } from './lib/theme';
  import { locale, loadLocale, setLocale, translator } from './lib/i18n';
  import * as fmt from './lib/format';
  import { statsToCsv, statsToJson } from './lib/export';
  import { createBridge, isTauriRuntime } from './lib/bridge';
  import ProvidersPanel from './lib/ProvidersPanel.svelte';
  import GitHubUpdates from './lib/GitHubUpdates.svelte';
  import type {
    ApprovalItem,
    ApprovalKind,
    PlanPreviewUi,
    RiskLevel,
    Role,
    RouterDecisionItem,
    RoutingMode,
    RunOptionsUi,
    SettingsUi,
    UiSnapshot,
    UiTask,
    UiTaskStatus,
  } from './lib/types';

  type ViewName = 'workspace' | 'onboarding' | 'stats' | 'decisions' | 'diagnostics' | 'providers' | 'settings';
  type RightTab = 'diff' | 'approvals' | 'router' | 'context' | 'memory' | 'artifacts';
  type BoardView = 'cards' | 'dag' | 'list' | 'timeline';

  const bridge = createBridge();
  let snap: UiSnapshot = bridge.getSnapshot();
  let unsub: (() => void) | undefined;

  let view: ViewName = 'workspace';
  let sidebarCollapsed = false;
  let rightCollapsed = false;
  let rightTab: RightTab = 'approvals';
  let boardView: BoardView = 'cards';
  let selectedThreadId: string | null = null;
  let threadFilter: 'all' | 'running' | 'waiting_approval' | 'error' | 'done' | 'deferred' = 'all';
  let searchQuery = '';

  let goal = '';
  let mode: RoutingMode = 'balanced';
  let modelChoice = 'auto';
  let effortChoice: 'auto' | 'low' | 'medium' | 'high' = 'auto';
  let budget = '';
  let urgent = false;
  let recipeChoice = 'auto';
  let attachments: { id: string; name: string; sizeBytes: number; warning?: string }[] = [];

  let planPreview: PlanPreviewUi | null = null;
  let expandedWhyTaskId: string | null = null;
  let expandedDecisionId: string | null = null;
  let decisionsFilterWrong = false;
  let statsFilterModel = 'all';

  let showOnboarding = false;
  let onboardingStep = 0;

  let showPalette = false;
  let paletteQuery = '';
  let showShortcuts = false;
  let dismissedIds: string[] = [];
  let settingsDraft: SettingsUi = JSON.parse(JSON.stringify(snap.settings));
  let diagnosticsCopied = false;
  let exportNote = '';
  let copiedTimer: ReturnType<typeof setTimeout> | null = null;
  let clockTimer: ReturnType<typeof setInterval> | null = null;
  let nowMs = Date.now();
  let mobileSidebarOpen = false;
  let mobileRightOpen = false;

  const STATUS_ICON: Record<UiTaskStatus, string> = {
    pending: '○',
    running: '▶',
    waiting_approval: '!',
    done: '✓',
    failed: '✕',
    deferred: '◷',
    paused: 'Ⅱ',
    cancelled: '■',
    blocked: '⊘',
  };
  const STATUS_KEY: Record<UiTaskStatus, string> = {
    pending: 'statusPending',
    running: 'statusRunning',
    waiting_approval: 'statusWaiting',
    done: 'statusDone',
    failed: 'statusError',
    deferred: 'statusDeferred',
    paused: 'statusPaused',
    cancelled: 'statusCancelled',
    blocked: 'statusBlocked',
  };
  const ONBOARDING_STEPS = [
    { title: 'onboardingFindCodex', body: 'onboardingFindCodexBody', icon: '⌘' },
    { title: 'onboardingLogin', body: 'onboardingLoginBody', icon: '⚿' },
    { title: 'onboardingProviders', body: 'onboardingProvidersBody', icon: '⇄' },
    { title: 'onboardingBenchmark', body: 'onboardingBenchmarkBody', icon: '◈' },
    { title: 'onboardingSecurity', body: 'onboardingSecurityBody', icon: '⛨' },
  ];

  let tr = (key: string, params?: Record<string, string | number>) => $translator(key, params);
  $: tr = $translator;
  $: curLocale = $locale;
  $: activeProject = snap.projects.find((p) => p.id === snap.activeProjectId) ?? snap.projects[0];
  $: filteredThreads = snap.threads.filter((th) => {
    const filterOk =
      threadFilter === 'all'
        ? true
        : threadFilter === 'error'
          ? th.status === 'failed'
          : th.status === threadFilter;
    const q = searchQuery.trim().toLowerCase();
    return filterOk && (!q || th.title.toLowerCase().includes(q) || th.model.toLowerCase().includes(q));
  });
  $: selectedThread = selectedThreadId ? snap.threads.find((th) => th.id === selectedThreadId) ?? null : null;
  $: boardTasks = snap.tasks.filter((t) => !selectedThreadId || t.threadId === selectedThreadId);
  $: pendingApprovals = snap.approvals.filter((a) => a.status === 'pending');
  $: weekly = snap.limits.find((l) => l.kind === 'weekly');
  $: fiveHour = snap.limits.find((l) => l.kind === '5h');
  $: activeTaskCount = snap.tasks.filter((t) => t.status === 'running' || t.status === 'waiting_approval').length;
  $: visibleNotifications = snap.notifications.filter((n) => !dismissedIds.includes(n.id)).slice(0, 4);
  $: fallbackLabel = snap.settings.fallback.filter((f) => f.enabled).map((f) => f.label).join(' → ');
  $: connectedProviders = snap.providers.filter((p) => p.connected).length;
  $: installedProviders = snap.providers.filter((p) => p.installed).length;
  $: codexBinaryCheck = snap.doctor.checks.find((c) => c.name === 'codex_binary');
  $: codexAuthCheck = snap.doctor.checks.find((c) => c.name === 'codex_auth');
  $: routerPreview = computeRouterPreview(goal, mode, modelChoice, weekly?.remainingPct ?? 100);
  $: statsModels = Array.from(new Set(snap.stats.rows.map((r) => r.model)));
  $: visibleStatsRows = statsFilterModel === 'all' ? snap.stats.rows : snap.stats.rows.filter((r) => r.model === statsFilterModel);
  $: filteredDecisions = decisionsFilterWrong ? snap.decisions.filter((d) => d.wrong) : snap.decisions;
  $: pendingApproval = pendingApprovals[0];
  $: activeDiffApproval = pendingApprovals.find((a) => a.kind === 'file' && a.diff?.length) ?? snap.approvals.find((a) => a.diff?.length);
  $: settingsRoleNames = Object.keys(settingsDraft.roles);
  $: paletteItems = buildPalette().filter((c) => !paletteQuery.trim() || c.label.toLowerCase().includes(paletteQuery.trim().toLowerCase()) || c.hint.toLowerCase().includes(paletteQuery.trim().toLowerCase()));
  $: onboardingStepDef = ONBOARDING_STEPS[Math.min(onboardingStep, ONBOARDING_STEPS.length - 1)];

  onMount(() => {
    const savedTheme = loadTheme();
    theme.set(savedTheme);
    const loc = loadLocale();
    locale.set(loc);
    document.documentElement.lang = loc;
    prefersDark.set(systemPrefersDark());
    applyTheme(document, savedTheme, systemPrefersDark());

    const mq = typeof window.matchMedia === 'function' ? window.matchMedia('(prefers-color-scheme: dark)') : null;
    const onScheme = (e: MediaQueryListEvent) => {
      prefersDark.set(e.matches);
      applyTheme(document, get(theme), e.matches);
    };
    mq?.addEventListener?.('change', onScheme);
    const unsubTheme = theme.subscribe((v) => {
      settingsDraft.theme = v;
      applyTheme(document, v, get(prefersDark));
    });
    const unsubLocale = locale.subscribe((l) => {
      document.documentElement.lang = l;
      settingsDraft.language = l;
    });
    (window as any).__hiveOnScheme = { mq, onScheme };
    const unsubStore = bridge.subscribe((s) => {
      snap = s;
    });
    unsub = () => {
      unsubStore();
      unsubTheme();
      unsubLocale();
      mq?.removeEventListener?.('change', onScheme);
    };
    clockTimer = setInterval(() => {
      nowMs = Date.now();
    }, 60000);

    // Deep links for screenshots/tests: ?view=stats&theme=light&lang=ru
    const params = new URLSearchParams(window.location.search);
    const qView = params.get('view');
    const qTheme = params.get('theme');
    const qLang = params.get('lang');
    if (qTheme === 'light' || qTheme === 'dark' || qTheme === 'system') {
      setTheme(qTheme);
      settingsDraft.theme = qTheme;
      applyTheme(document, qTheme, get(prefersDark));
    }
    if (qLang === 'en' || qLang === 'ru') {
      setLocale(qLang);
      settingsDraft.language = qLang;
    }
    if (qView === 'onboarding') {
      showOnboarding = true;
      view = 'onboarding';
      if (params.get('step')) onboardingStep = Math.max(0, Math.min(4, Number(params.get('step')) || 0));
    } else if (qView === 'stats' || qView === 'decisions' || qView === 'diagnostics' || qView === 'providers' || qView === 'settings' || qView === 'workspace') {
      view = qView;
      if (qView === 'settings') settingsDraft = JSON.parse(JSON.stringify(snap.settings));
    }
    if (params.get('tab') === 'approvals') rightTab = 'approvals';
  });

  onDestroy(() => {
    unsub?.();
    if (clockTimer) clearInterval(clockTimer);
    if (copiedTimer) clearTimeout(copiedTimer);
    bridge.dispose();
  });

  // ---------- helpers ----------
  function riskKey(r: RiskLevel): string {
    return r === 'read' ? 'riskRead' : r === 'write' ? 'riskWrite' : r === 'network' ? 'riskNetwork' : 'riskOutside';
  }
  function kindKey(k: ApprovalKind): string {
    return k === 'command' ? 'kindCommand' : k === 'file' ? 'kindFile' : 'kindPermissions';
  }
  function riskIcon(r: RiskLevel): string {
    return r === 'read' ? '◉' : r === 'write' ? '✎' : r === 'network' ? '⇅' : '⚠';
  }
  function roleLabel(role: Role | string): string {
    const key = 'role' + role.split('-').map((p) => p.charAt(0).toUpperCase() + p.slice(1)).join('');
    const label = tr(key);
    return label === key ? role : label;
  }
  function approvalStatusLabel(s: ApprovalItem['status']): string {
    return s === 'pending' ? tr('approvalPending') : s === 'allowed' ? tr('approvalAllowed') : s === 'denied' ? tr('approvalDenied') : tr('approvalSession');
  }
  function taskDecision(taskId: string): RouterDecisionItem | undefined {
    return snap.decisions.find((d) => d.taskId === taskId);
  }
  function toggleWhy(taskId: string) {
    expandedWhyTaskId = expandedWhyTaskId === taskId ? null : taskId;
  }
  function openDecisionForTask(taskId: string) {
    const d = taskDecision(taskId);
    expandedWhyTaskId = null;
    view = 'decisions';
    if (d) expandedDecisionId = d.id;
    mobileSidebarOpen = false;
  }
  function computeRouterPreview(goalText: string, modeValue: RoutingMode, modelValue: string, weeklyRemainingPct: number) {
    const base = fmt.estimateTaskPreview({ goal: goalText || 'Add CSV export with tests', mode: modeValue });
    let tier = base.tier;
    let low = base.estLowPct;
    let high = base.estHighPct;
    if (modelValue === 'runtime-deep') {
      tier = 'high';
      low = 4.8;
      high = 9.6;
    } else if (modelValue === 'runtime-fast') {
      tier = 'low';
      low = 1.2;
      high = 2.4;
    } else if (modelValue.startsWith('local')) {
      tier = 'medium';
      low = 0;
      high = 0;
    }
    const mentionCount = Math.max(1, (goalText.match(/@[\w./:-]+/g) ?? []).length);
    return fmt.formatRouterPreview(curLocale, {
      tier,
      filesCount: mentionCount,
      testsPresent: true,
      weeklyRemainingPct,
      estLowPct: low,
      estHighPct: high,
    });
  }

  function optionsFromComposer(): RunOptionsUi {
    const providerPin = modelChoice === 'runtime-deep' || modelChoice === 'runtime-fast' ? 'codex' : modelChoice.startsWith('local') ? 'local' : undefined;
    const budgetVal = Number.parseFloat(budget);
    return {
      mode,
      providerPin,
      modelPin: modelChoice === 'auto' ? undefined : modelChoice,
      effortPin: effortChoice === 'auto' ? undefined : effortChoice,
      budgetPct: Number.isFinite(budgetVal) && budgetVal > 0 ? budgetVal : undefined,
      urgent,
      recipe: recipeChoice === 'auto' ? undefined : recipeChoice,
      attachments,
    };
  }

  async function handleRun() {
    if (!goal.trim()) return;
    const opts = optionsFromComposer();
    const text = goal;
    goal = '';
    attachments = [];
    selectedThreadId = null;
    view = 'workspace';
    await bridge.submitTask(text, opts);
    await tick();
    const el = document.getElementById('composer-goal');
    el?.focus();
  }

  async function handlePreview() {
    if (!goal.trim()) {
      goal = 'Add CSV export with tests and docs';
    }
    planPreview = await bridge.previewPlan(goal, recipeChoice === 'auto' ? undefined : recipeChoice);
  }

  async function confirmPlan() {
    if (!planPreview) return;
    const plan = planPreview;
    planPreview = null;
    goal = '';
    attachments = [];
    selectedThreadId = null;
    view = 'workspace';
    await bridge.confirmPlan(plan);
  }

  function onFileAttach(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const files = Array.from(input.files ?? []);
    for (const file of files) {
      const ok = /\.(png|jpe?g|webp)$/i.test(file.name);
      if (!ok || file.size > 10 * 1024 * 1024) continue;
      const warning = /(secret|key|token|password|credential)/i.test(file.name)
        ? `Possible secret in filename "${file.name}" — review before sending to a model.`
        : undefined;
      attachments = [...attachments, { id: `att_${Date.now()}_${attachments.length}`, name: file.name, sizeBytes: file.size, warning }];
    }
    input.value = '';
  }

  function removeAttachment(id: string) {
    attachments = attachments.filter((a) => a.id !== id);
  }

  function handleComposerKey(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') {
      e.preventDefault();
      handleRun();
    }
  }

  function isEditable(target: EventTarget | null): boolean {
    const el = target as HTMLElement | null;
    if (!el) return false;
    return ['INPUT', 'TEXTAREA', 'SELECT'].includes(el.tagName) || el.isContentEditable;
  }

  function handleKeydown(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      showPalette = !showPalette;
      paletteQuery = '';
      return;
    }
    if (e.key === 'Escape') {
      if (showPalette || showShortcuts || planPreview) {
        showPalette = false;
        showShortcuts = false;
        planPreview = null;
      }
      return;
    }
    if (showPalette || planPreview) return;
    if (isEditable(e.target)) return;
    if (e.key === '?') {
      e.preventDefault();
      showShortcuts = !showShortcuts;
      return;
    }
    if ((e.key === 'a' || e.key === 'd') && pendingApprovals.length > 0 && view === 'workspace' && rightTab === 'approvals') {
      e.preventDefault();
      const first = pendingApprovals[0];
      void bridge.decideApproval(first.id, e.key === 'a' ? 'allow' : 'deny');
    }
  }

  function openView(next: ViewName) {
    view = next;
    mobileSidebarOpen = false;
    if (next === 'settings') settingsDraft = JSON.parse(JSON.stringify(snap.settings));
    if (next === 'onboarding') {
      showOnboarding = true;
      onboardingStep = 0;
    }
  }

  function selectThread(id: string | null) {
    selectedThreadId = id;
    mobileSidebarOpen = false;
    if (view !== 'workspace') view = 'workspace';
  }

  function cycleTheme() {
    const order = ['dark', 'light', 'system'] as const;
    const cur = get(theme);
    const next = order[(order.indexOf(cur) + 1) % order.length];
    setTheme(next);
    settingsDraft.theme = next;
  }

  function toggleLanguage() {
    const next = curLocale === 'en' ? 'ru' : 'en';
    setLocale(next);
    settingsDraft.language = next;
  }

  function dismissNotification(id: string) {
    dismissedIds = [...dismissedIds, id];
  }

  async function decideApproval(id: string, decision: 'allow' | 'deny' | 'session') {
    await bridge.decideApproval(id, decision);
  }

  async function saveSettings() {
    await bridge.updateSettings(settingsDraft);
    setTheme(settingsDraft.theme);
    setLocale(settingsDraft.language);
    view = 'workspace';
    await tick();
  }

  function updateRole(role: string, key: 'provider' | 'model' | 'effort' | 'permissions', value: string) {
    settingsDraft = {
      ...settingsDraft,
      roles: { ...settingsDraft.roles, [role]: { ...settingsDraft.roles[role], [key]: value } },
    };
  }
  function toggleFallback(index: number) {
    settingsDraft = {
      ...settingsDraft,
      fallback: settingsDraft.fallback.map((f, i) => (i === index ? { ...f, enabled: !f.enabled } : f)),
    };
  }
  function toggleMcp(index: number) {
    settingsDraft = {
      ...settingsDraft,
      mcpServers: settingsDraft.mcpServers.map((m, i) => (i === index ? { ...m, enabled: !m.enabled } : m)),
    };
  }
  function setDraft<K extends keyof SettingsUi>(key: K, value: SettingsUi[K]) {
    settingsDraft = { ...settingsDraft, [key]: value };
  }
  function setHook(key: keyof SettingsUi['hooks'], value: string) {
    settingsDraft = { ...settingsDraft, hooks: { ...settingsDraft.hooks, [key]: value } };
  }
  function setPolicy(key: keyof SettingsUi['commandPolicy'], value: string) {
    settingsDraft = {
      ...settingsDraft,
      commandPolicy: {
        ...settingsDraft.commandPolicy,
        [key]: value.split('\n').map((s) => s.trim()).filter(Boolean),
      },
    };
  }

  function finishOnboarding() {
    showOnboarding = false;
    onboardingStep = 0;
    view = 'workspace';
    try {
      localStorage.setItem('hiveroute.onboarded', '1');
    } catch {
      /* ignore */
    }
    void bridge.updateSettings({});
  }

  async function copyDiagnostics() {
    const report = {
      status: snap.doctor.status,
      checks: snap.doctor.checks,
      versions: snap.doctor.versions,
      paths: snap.doctor.paths,
      metrics: snap.doctor.metrics,
    };
    const text = JSON.stringify(report, null, 2);
    try {
      await navigator.clipboard?.writeText(text);
    } catch {
      /* clipboard may be unavailable in tests */
    }
    diagnosticsCopied = true;
    if (copiedTimer) clearTimeout(copiedTimer);
    copiedTimer = setTimeout(() => (diagnosticsCopied = false), 2200);
  }

  function downloadText(name: string, mime: string, content: string) {
    exportNote = `Exported ${name}`;
    try {
      const blob = new Blob([content], { type: mime });
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = name;
      a.click();
      URL.revokeObjectURL(url);
    } catch {
      /* jsdom / restricted environment */
    }
  }

  function exportStats(kind: 'json' | 'csv') {
    if (kind === 'csv') downloadText('hiveroute-stats.csv', 'text/csv', statsToCsv(snap.stats.rows));
    else downloadText('hiveroute-stats.json', 'application/json', statsToJson(snap.stats));
  }

  function buildPalette(): { id: string; label: string; hint: string; run: () => void }[] {
    return [
      { id: 'run', label: tr('cmdRun'), hint: 'Ctrl+Enter', run: () => { view = 'workspace'; setTimeout(() => document.getElementById('composer-goal')?.focus(), 0); } },
      { id: 'stats', label: tr('cmdStats'), hint: '', run: () => openView('stats') },
      { id: 'decisions', label: tr('cmdDecisions'), hint: '', run: () => openView('decisions') },
      { id: 'diagnostics', label: tr('cmdDiagnostics'), hint: '', run: () => openView('diagnostics') },
      { id: 'providers', label: tr('cmdProviders'), hint: '', run: () => openView('providers') },
      { id: 'settings', label: tr('cmdSettings'), hint: '', run: () => openView('settings') },
      { id: 'theme', label: tr('cmdLight'), hint: '', run: () => { cycleTheme(); } },
      { id: 'lang', label: tr('cmdLanguage'), hint: '', run: () => { toggleLanguage(); } },
      { id: 'onboarding', label: tr('cmdOnboarding'), hint: '', run: () => { showOnboarding = true; openView('onboarding'); } },
    ];
  }

  function runPaletteItem(item: { run: () => void }) {
    showPalette = false;
    paletteQuery = '';
    item.run();
  }

  function paletteKey(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      showPalette = false;
    } else if (e.key === 'Enter' && paletteItems.length > 0) {
      e.preventDefault();
      runPaletteItem(paletteItems[0]);
    }
  }

  // ---------- DAG / timeline helpers ----------
  function dagLevels(tasks: UiTask[]): UiTask[][] {
    const depth = new Map<string, number>();
    const byId = new Map(tasks.map((t) => [t.id, t]));
    const visit = (id: string): number => {
      if (depth.has(id)) return depth.get(id)!;
      const t = byId.get(id);
      if (!t) return 0;
      depth.set(id, 0);
      let d = 0;
      for (const dep of t.deps) if (byId.has(dep)) d = Math.max(d, visit(dep) + 1);
      depth.set(id, d);
      return d;
    };
    for (const t of tasks) visit(t.id);
    const max = Math.max(0, ...Array.from(depth.values()));
    const levels: UiTask[][] = Array.from({ length: max + 1 }, () => []);
    for (const t of tasks) levels[depth.get(t.id) ?? 0].push(t);
    return levels;
  }
  function criticalTaskIds(tasks: UiTask[]): Set<string> {
    if (!tasks.length) return new Set();
    const byId = new Map(tasks.map((t) => [t.id, t]));
    const len = new Map<string, number>();
    const prev = new Map<string, string | null>();
    const visit = (id: string): number => {
      if (len.has(id)) return len.get(id)!;
      const t = byId.get(id);
      if (!t) return 0;
      len.set(id, 1);
      let best = 0;
      let bestDep: string | null = null;
      for (const dep of t.deps) {
        if (!byId.has(dep)) continue;
        const l = visit(dep);
        if (l > best) {
          best = l;
          bestDep = dep;
        }
      }
      len.set(id, best + 1);
      prev.set(id, bestDep);
      return best + 1;
    };
    let end: string | null = null;
    let best = 0;
    for (const t of tasks) {
      const l = visit(t.id);
      if (l > best) {
        best = l;
        end = t.id;
      }
    }
    const path = new Set<string>();
    let cur = end;
    while (cur) {
      path.add(cur);
      cur = prev.get(cur) ?? null;
    }
    return path;
  }
  function timelineRows(tasks: UiTask[]): { task: UiTask; left: number; width: number; label: string }[] {
    if (!tasks.length) return [];
    const start = Math.min(...tasks.map((t) => (t.startedAt || nowMs - t.elapsedMs || nowMs)));
    const end = Math.max(nowMs, ...tasks.map((t) => (t.startedAt || nowMs) + Math.max(t.elapsedMs, 1000)));
    const span = Math.max(1, end - start);
    return tasks.map((t) => {
      const ts = t.startedAt || nowMs - t.elapsedMs;
      const dur = Math.max(t.elapsedMs, t.status === 'running' ? 1500 : 1000);
      const left = Math.max(0, Math.min(94, ((ts - start) / span) * 100));
      const width = Math.max(6, Math.min(100 - left, (dur / span) * 100));
      const label = t.status === 'pending' ? tr('statusPending') : `${fmt.formatDuration(t.elapsedMs)} · ${t.model}`;
      return { task: t, left, width, label };
    });
  }
  function statusSummary() {
    return `${activeTaskCount} ${tr('active')} · ${snap.tasks.length} ${tr('agents')}`;
  }
  async function rescanProviders() {
    await bridge.runDoctor();
    await bridge.refreshProviders?.();
  }
  function openProvidersSettings() {
    openView('providers');
    void bridge.refreshProviders?.();
  }
</script>

<svelte:window onkeydown={handleKeydown} />

<div class="shell">
  <!-- ================= Top bar ================= -->
  <header class="topbar">
    <button class="btn ghost small hide-sm" aria-label={tr('navWorkspace')} title="Toggle sidebar" onclick={() => (mobileSidebarOpen = !mobileSidebarOpen)}>☰</button>
    <div class="brand" aria-label={tr('appName')}>
      <span class="brand-mark" aria-hidden="true">H</span>
      <span class="brand-name">{tr('appName')}</span>
      <span class="brand-sub hide-sm">{tr('appTagline')}</span>
    </div>
    <nav class="view-actions hide-sm" aria-label="Primary navigation">
      <button class="btn ghost small" class:active={view === 'workspace'} onclick={() => openView('workspace')}>{tr('navWorkspace')}</button>
      <button class="btn ghost small" class:active={view === 'stats'} onclick={() => openView('stats')}>{tr('navStats')}</button>
      <button class="btn ghost small" class:active={view === 'decisions'} onclick={() => openView('decisions')}>{tr('navDecisions')}</button>
      <button class="btn ghost small" class:active={view === 'diagnostics'} onclick={() => openView('diagnostics')}>{tr('navDiagnostics')}</button>
      <button class="btn ghost small" class:active={view === 'providers'} onclick={() => openView('providers')}>{tr('navProviders')}</button>
      <button class="btn ghost small" class:active={view === 'settings'} onclick={() => openView('settings')}>{tr('navSettings')}</button>
    </nav>
    <span class="topbar-spacer"></span>
    <div class="limit-cluster" aria-label={tr('limits')}>
      {#if fiveHour}
        <div class="limit-meter" title={`${tr('fiveHour')}: ${fmt.formatPct(fiveHour.remainingPct)}% ${tr('remaining')}`}>
          <div class="limit-head">
            <span>{tr('fiveHour')} · {tr('inTime', { time: fmt.formatResetIn(fiveHour.resetsAtMs, nowMs) || '—' })}</span>
            <strong>{fmt.formatPct(fiveHour.remainingPct)}% {tr('remaining')}</strong>
          </div>
          <div class="limit-track" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow={fiveHour.remainingPct} aria-label={tr('fiveHour')}>
            <div class="limit-fill {fmt.limitTone(fiveHour.remainingPct)}" style={`width:${fiveHour.remainingPct}%`}></div>
          </div>
        </div>
      {/if}
      {#if weekly}
        <div class="limit-meter" title={`${tr('weekly')}: ${fmt.formatPct(weekly.remainingPct)}% ${tr('remaining')}`}>
          <div class="limit-head">
            <span>{tr('weekly')} · {tr('inTime', { time: fmt.formatResetIn(weekly.resetsAtMs, nowMs) || '—' })}</span>
            <strong>{fmt.formatPct(weekly.remainingPct)}% {tr('remaining')}</strong>
          </div>
          <div class="limit-track" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow={weekly.remainingPct} aria-label={tr('weekly')}>
            <div class="limit-fill {fmt.limitTone(weekly.remainingPct)}" style={`width:${weekly.remainingPct}%`}></div>
          </div>
        </div>
      {/if}
    </div>
    {#if snap.doctor.versions.codex}
      <span class="pill accent hide-sm" title={tr('activeProvider')}>Codex {snap.doctor.versions.codex}</span>
    {/if}
    {#if fallbackLabel}
      <span class="pill hide-sm" title={tr('fallbackChain')}>{fallbackLabel}</span>
    {/if}
    {#if weekly && weekly.remainingPct < 30}
      <span class="pill warn">{tr('economyMode')}</span>
    {/if}
    {#if snap.settings.reservePct > 0}
      <span class="pill hide-sm">{tr('reserveMode', { pct: snap.settings.reservePct })}</span>
    {/if}
    <button class="btn small" onclick={() => { rightCollapsed = false; rightTab = 'approvals'; mobileRightOpen = !mobileRightOpen; }} aria-label={tr('approvals')}>
      <span class="icon" aria-hidden="true">!</span> {tr('approvals')} {#if pendingApprovals.length > 0}<span class="pill warn">{pendingApprovals.length}</span>{/if}
    </button>
    <button class="btn ghost small" onclick={() => { showPalette = true; paletteQuery = ''; }} aria-label={tr('commandPalette')} title="Ctrl/Cmd+K">⌘K</button>
    <button class="btn ghost small mono" onclick={toggleLanguage} aria-label={tr('language')}>{curLocale.toUpperCase()}</button>
    <button class="btn ghost small" onclick={cycleTheme} aria-label={tr('theme')} title={tr('theme')}>{$resolvedTheme === 'dark' ? '☾' : '☀'}</button>
    <button class="btn ghost small" onclick={() => { showOnboarding = true; openView('onboarding'); }} aria-label={tr('navOnboarding')} title={tr('navOnboarding')}>?</button>
  </header>

  <!-- ================= Main 3-column area ================= -->
  <div class="main" class:sidebar-collapsed={sidebarCollapsed} class:right-collapsed={rightCollapsed}>
    <!-- Sidebar -->
    {#if !sidebarCollapsed}
      <aside class="sidebar" class:mobile-open={mobileSidebarOpen} aria-label={tr('projects')}>
        <div class="side-section">
          <div class="side-title">
            <span>{tr('projects')}</span>
            <button class="btn ghost small" aria-label="Collapse sidebar" onclick={() => (sidebarCollapsed = true)}>‹</button>
          </div>
          <select class="select project-select" aria-label={tr('project')} value={snap.activeProjectId}>
            {#if snap.projects.length === 0}
              <option value="">{tr('noProject')}</option>
            {/if}
            {#each snap.projects as p}
              <option value={p.id}>{p.name}</option>
            {/each}
          </select>
          <div class="thread-meta" style="margin-top:5px">{activeProject ? `${activeProject.branch} · ${activeProject.rootPath}` : tr('noProject')}</div>
        </div>
        <div class="side-section">
          <div class="side-title"><span>{tr('searchHistory')}</span></div>
          <div class="search-row">
            <input class="input" style="flex:1;min-width:0" type="search" placeholder={tr('searchPlaceholder')} aria-label={tr('searchPlaceholder')} bind:value={searchQuery} />
          </div>
          <div class="thread-filters" role="group" aria-label="Thread status filter">
            {#each [['all', 'all'], ['running', 'statusRunning'], ['waiting_approval', 'statusWaiting'], ['error', 'statusError'], ['done', 'statusDone'], ['deferred', 'statusDeferred']] as [val, key]}
              <button class="filter-chip" class:active={threadFilter === val} onclick={() => (threadFilter = val as typeof threadFilter)}>{tr(key)}</button>
            {/each}
          </div>
        </div>
        <div class="thread-list" aria-label={tr('threads')}>
          <button class="thread-item" class:active={selectedThreadId === null} onclick={() => selectThread(null)}>
            <div class="thread-item-top">
              <span class="thread-title">{tr('all')} · {tr('workspace')}</span>
              <span class="thread-meta">{snap.tasks.length}</span>
            </div>
            <div class="thread-meta">{tr('board')} · {statusSummary()}</div>
          </button>
          {#each filteredThreads as th (th.id)}
            <button class="thread-item" class:active={selectedThreadId === th.id} onclick={() => selectThread(th.id)}>
              <div class="thread-item-top">
                <span class="thread-title">{th.title}</span>
                <span class="status-dot {th.status}" title={tr(STATUS_KEY[th.status])} aria-hidden="true"></span>
              </div>
              <div class="thread-meta">
                <span aria-hidden="true">{STATUS_ICON[th.status]}</span> {tr(STATUS_KEY[th.status])} · {th.model} · {fmt.formatResetIn(th.updatedAt, nowMs)} {tr('elapsed')}
              </div>
            </button>
          {:else}
            <p class="muted" style="padding:8px;font-size:11px">{tr('noThreads')}</p>
          {/each}
        </div>
        <div class="sidebar-foot">
          {tr('lastUpdated', { time: fmt.formatResetIn(nowMs - 1000, nowMs) })} · {isTauriRuntime() ? tr('desktopBridge') : tr('browserPreview')}
        </div>
      </aside>
    {:else}
      <aside class="sidebar" aria-label="Collapsed sidebar">
        <div class="side-section">
          <button class="btn ghost small" aria-label="Expand sidebar" title="Expand sidebar" onclick={() => (sidebarCollapsed = false)}>›</button>
        </div>
      </aside>
    {/if}

    <!-- Center -->
    <main class="center" aria-label={tr('workspace')}>
      <div class="center-scroll" id="center-content">
        {#if view === 'workspace'}
          {#if showOnboarding}
            <!-- Onboarding is rendered as full view below if view==='onboarding'; here workspace only -->
          {/if}
          <div class="view-head">
            <div>
              <h1>{tr('board')}</h1>
              <p>{selectedThread ? `${selectedThread.title} · ${tr(STATUS_KEY[selectedThread.status])}` : `${activeProject?.name ?? tr('noProject')} · ${selectedThreadId ? '' : tr('all')} ${tr('threads')}`} · {statusSummary()} · {weekly ? `${tr('weekly')} ${fmt.formatPct(weekly.remainingPct)}%` : ''}</p>
            </div>
            <div class="view-actions">
              <div class="seg" role="group" aria-label="Board view">
                {#each [['cards', 'viewCards'], ['dag', 'viewDag'], ['list', 'viewList'], ['timeline', 'viewTimeline']] as [v, key]}
                  <button class:active={boardView === v} onclick={() => (boardView = v as BoardView)}>{tr(key)}</button>
                {/each}
              </div>
              <button class="btn small danger" onclick={() => bridge.stopSwarm()} disabled={activeTaskCount === 0}>{tr('stopSwarm')}</button>
              <button class="btn small" onclick={() => bridge.rollbackTask(snap.tasks.find((t) => t.status === 'failed')?.id ?? 'tsk_impl')} title={tr('rollbackSwarm')}><span class="icon" aria-hidden="true">↺</span> {tr('rollback')}</button>
            </div>
          </div>

          {#if boardTasks.length === 0}
            <div class="empty" role="status">
              <div class="brand-mark" aria-hidden="true" style="width:34px;height:34px;font-size:16px">H</div>
              <h2>{tr('emptyBoardTitle')}</h2>
              <p>{tr('emptyBoardBody')}</p>
              <div class="example-list">
                <button class="btn small" onclick={() => { goal = tr('emptyExampleBug'); }}>{tr('emptyExampleBug')}</button>
                <button class="btn small" onclick={() => { goal = tr('emptyExampleFeature'); }}>{tr('emptyExampleFeature')}</button>
                <button class="btn small" onclick={() => { goal = tr('emptyExampleAudit'); }}>{tr('emptyExampleAudit')}</button>
              </div>
            </div>
          {:else if boardView === 'cards'}
            <div class="card-grid">
              {#each boardTasks as task (task.id)}
                {@const decision = taskDecision(task.id)}
                <article class="agent-card {task.status}" aria-label={`${roleLabel(task.role)}: ${task.title}`}>
                  <div class="agent-top">
                    <div>
                      <div class="agent-role">{roleLabel(task.role)} {#if task.pinned}<span class="pill accent" style="margin-left:4px">{tr('manualPin')}</span>{/if}</div>
                      <div class="agent-title">{task.title}</div>
                    </div>
                    <span class="pill {task.status === 'done' ? 'ok' : task.status === 'failed' ? 'err' : task.status === 'waiting_approval' ? 'warn' : task.status === 'running' ? 'info' : ''}">
                      <span aria-hidden="true">{STATUS_ICON[task.status]}</span> {tr(STATUS_KEY[task.status])}
                    </span>
                  </div>
                  <div class="agent-model">
                    <span>{task.provider} / {task.model}</span>
                    <span class="pill">{task.effort}</span>
                    <span class="pill violet">{task.tier}</span>
                  </div>
                  <div class="agent-action">{task.currentAction}</div>
                  <div class="progress-track" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow={Math.round(task.progress * 100)} aria-label={`${tr('progress')} ${task.title}`}>
                    <div class="progress-fill {task.status}" style={`width:${Math.round(task.progress * 100)}%`}></div>
                  </div>
                  <div class="agent-stats">
                    <span>{Math.round(task.progress * 100)}%</span>
                    <span><strong>{fmt.formatTokens(task.tokens)}</strong> {tr('tokens')}</span>
                    <span><strong>{fmt.formatPct(task.costPct)}%</strong> {tr('costPct')}</span>
                    <span><strong>{fmt.formatDuration(task.elapsedMs)}</strong> {tr('elapsed')}</span>
                  </div>
                  {#if task.deps.length > 0 || task.claimedFiles.length > 0}
                    <div class="chips">
                      {#each task.deps as dep}<span class="chip">← {dep.replace('tsk_', '')}</span>{/each}
                      {#each task.claimedFiles as f}<span class="chip">✎ {f}</span>{/each}
                    </div>
                  {/if}
                  {#if task.error}
                    <div class="agent-error" role="alert"><span aria-hidden="true">✕</span> {task.error}</div>
                  {/if}
                  {#if task.approvalId && snap.approvals.find((a) => a.id === task.approvalId)?.status === 'pending'}
                    <div class="warn-box">
                      <span><span aria-hidden="true">!</span> {tr('approvalsPending', { n: 1 })}: {snap.approvals.find((a) => a.id === task.approvalId)?.summary}</span>
                      <div class="chips">
                        <button class="btn small primary" onclick={() => decideApproval(task.approvalId!, 'allow')}>{tr('approve')}</button>
                        <button class="btn small" onclick={() => decideApproval(task.approvalId!, 'session')}>{tr('allowSession')}</button>
                        <button class="btn small danger" onclick={() => decideApproval(task.approvalId!, 'deny')}>{tr('deny')}</button>
                      </div>
                    </div>
                  {/if}
                  {#if expandedWhyTaskId === task.id && decision}
                    <div class="why-box">
                      <strong>{decision.reason}</strong>
                      {#each decision.rules as r}
                        <div class="rule"><span class="muted">{r.rule}:</span> {r.detail}</div>
                      {/each}
                      <div class="chips">
                        <span class="pill ok">{tr('decisionsConfidence')} {Math.round(decision.confidence * 100)}%</span>
                        <span class="pill accent">{tr('estCost')} {fmt.formatRange(decision.estLowPct, decision.estHighPct)}</span>
                        <span class="pill">{decision.provider}/{decision.model}</span>
                      </div>
                      <div>
                        <button class="btn small ghost" onclick={() => openDecisionForTask(task.id)}>{tr('decisionsTrace')} →</button>
                      </div>
                    </div>
                  {/if}
                  <div class="agent-actions">
                    {#if task.status === 'running' || task.status === 'pending'}
                      <button class="btn small" onclick={() => bridge.pauseTask(task.id)}>{tr('pause')}</button>
                    {:else if task.status === 'paused'}
                      <button class="btn small" onclick={() => bridge.resumeTask(task.id)}>{tr('resume')}</button>
                    {/if}
                    {#if !['done', 'cancelled'].includes(task.status)}
                      <button class="btn small" onclick={() => bridge.stopTask(task.id)}>{tr('stop')}</button>
                    {/if}
                    <button class="btn small" class:active={task.pinned} onclick={() => bridge.switchTaskModel(task.id, task.model === 'runtime-deep' ? 'runtime-fast' : 'runtime-deep')} title={tr('switchModel')}>⇄ {tr('switchModel')}</button>
                    {#if task.status === 'failed' || task.status === 'cancelled' || task.status === 'done'}
                      <button class="btn small" onclick={() => bridge.retryTask(task.id, true)} title={tr('retryOther')}>↻ {tr('retry')}</button>
                    {/if}
                    <button class="btn small" aria-label={tr('rollback')} title={tr('rollback')} onclick={() => bridge.rollbackTask(task.id)}>↺</button>
                    <button class="btn small ghost" aria-expanded={expandedWhyTaskId === task.id} onclick={() => toggleWhy(task.id)}>{expandedWhyTaskId === task.id ? tr('hideWhy') : tr('why')}</button>
                  </div>
                </article>
              {/each}
            </div>
          {:else if boardView === 'dag'}
            {@const levels = dagLevels(boardTasks)}
            {@const crit = criticalTaskIds(boardTasks)}
            <div class="dag-wrap" aria-label="DAG view">
              {#each levels as level, i}
                <div class="dag-col">
                  <div class="dag-col-title">Level {i} · {level.length}</div>
                  {#each level as task (task.id)}
                    <button class="dag-node {task.status}" class:critical={crit.has(task.id)} onclick={() => toggleWhy(task.id)} title={tr('why')}>
                      <span class="dag-node-title">{roleLabel(task.role)} · {task.title}</span>
                      <span class="dag-node-meta">{STATUS_ICON[task.status]} {tr(STATUS_KEY[task.status])} · {task.model} · {task.tier}</span>
                      {#if task.deps.length > 0}<span class="dag-deps">deps: {task.deps.map((d) => d.replace('tsk_', '')).join(', ')}</span>{/if}
                      {#if crit.has(task.id)}<span class="pill accent" style="width:max-content">{tr('board')} critical path</span>{/if}
                    </button>
                  {/each}
                </div>
              {/each}
            </div>
            {#if expandedWhyTaskId && taskDecision(expandedWhyTaskId)}
              {@const d = taskDecision(expandedWhyTaskId)!}
              <div class="why-box" style="margin-top:10px">
                <strong>{tr('why')} {expandedWhyTaskId}: {d.reason}</strong>
                {#each d.rules as r}<div class="rule">{r.rule}: {r.detail}</div>{/each}
                <button class="btn small ghost" onclick={() => openDecisionForTask(expandedWhyTaskId!)}>{tr('decisionsTrace')} →</button>
              </div>
            {/if}
          {:else if boardView === 'list'}
            <div class="table-wrap">
              <table class="data">
                <thead>
                  <tr><th>{tr('statusBarAgents')}</th><th>{tr('role')}</th><th>{tr('model')}</th><th>{tr('tier')}</th><th>{tr('statusBarAgents')}</th><th class="num">{tr('progress')}</th><th class="num">{tr('tokens')}</th><th class="num">{tr('costPct')}</th><th class="num">{tr('elapsed')}</th><th></th></tr>
                </thead>
                <tbody>
                  {#each boardTasks as task (task.id)}
                    <tr>
                      <td>{task.title}</td>
                      <td>{roleLabel(task.role)}</td>
                      <td class="mono">{task.provider}/{task.model} · {task.effort}</td>
                      <td><span class="pill violet">{task.tier}</span></td>
                      <td><span class="pill {task.status === 'done' ? 'ok' : task.status === 'failed' ? 'err' : task.status === 'running' ? 'info' : task.status === 'waiting_approval' ? 'warn' : ''}">{STATUS_ICON[task.status]} {tr(STATUS_KEY[task.status])}</span></td>
                      <td class="num">{Math.round(task.progress * 100)}%</td>
                      <td class="num">{fmt.formatTokens(task.tokens)}</td>
                      <td class="num">{fmt.formatPct(task.costPct)}%</td>
                      <td class="num">{fmt.formatDuration(task.elapsedMs)}</td>
                      <td><button class="btn small ghost" onclick={() => toggleWhy(task.id)}>{tr('why')}</button></td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          {:else}
            <div class="timeline" aria-label="Timeline view">
              {#each timelineRows(boardTasks) as row (row.task.id)}
                <div class="timeline-row">
                  <div>
                    <div class="agent-title" style="font-size:14px">{row.task.title}</div>
                    <div class="thread-meta">{roleLabel(row.task.role)} · {row.task.model}</div>
                  </div>
                  <div class="timeline-lane">
                    <div class="timeline-bar {row.task.status}" style={`left:${row.left}%;width:${row.width}%`} title={row.label}>{row.label}</div>
                  </div>
                  <div class="thread-meta mono">{fmt.formatDuration(row.task.elapsedMs)} · {fmt.formatPct(row.task.costPct)}%</div>
                </div>
              {/each}
              <div class="legend"><span><i></i>baseline</span><span><i class="actual" style="background:var(--info)"></i>running / done / waiting</span><span class="muted">Bars show elapsed task time; model switches are pinned on the board.</span></div>
            </div>
          {/if}
        {:else if view === 'onboarding'}
          <div class="onboarding">
            <div class="view-head">
              <div>
                <h1>{tr('onboardingTitle')}</h1>
                <p>{tr('onboardingStep', { current: onboardingStep + 1, total: ONBOARDING_STEPS.length })} · {tr(onboardingStepDef.title)}</p>
              </div>
              <button class="btn ghost small" onclick={() => { showOnboarding = false; openView('workspace'); }}>{tr('close')}</button>
            </div>
            <div class="step-dots" aria-hidden="true">
              {#each ONBOARDING_STEPS as _, i}
                <button class="step-dot" class:active={i === onboardingStep} class:done={i < onboardingStep} aria-label={`Step ${i + 1}`} onclick={() => (onboardingStep = i)} style="border:0;padding:0"></button>
              {/each}
            </div>
            <section class="onboarding-card" aria-label={tr(onboardingStepDef.title)}>
              <div style="display:flex;align-items:center;gap:10px">
                <span class="brand-mark" aria-hidden="true" style="width:32px;height:32px;font-size:16px">{onboardingStepDef.icon}</span>
                <h2>{tr(onboardingStepDef.title)}</h2>
              </div>
              <p class="muted" style="margin:0;max-width:600px">{tr(onboardingStepDef.body)}</p>

              {#if onboardingStep === 0}
                <div class="panel-card">
                  {#if snap.doctor.checks.length === 0}
                    <div class="kv"><span>Codex</span><strong class="muted">{tr('notCheckedYet')}</strong></div>
                  {:else}
                    {#each snap.doctor.checks.filter((c) => c.name.startsWith('codex')) as check}
                      <div class="kv">
                        <span class="mono">{check.name}</span>
                        <strong style={`color:${check.status === 'ok' ? 'var(--ok)' : check.status === 'warn' ? 'var(--warn)' : 'var(--err)'}`}>
                          {check.status === 'ok' ? '✓' : check.status === 'warn' ? '!' : '✕'} {check.detail}
                        </strong>
                      </div>
                    {/each}
                  {/if}
                  <div class="chips">
                    <button class="btn small" onclick={rescanProviders}>{tr('runChecks')}</button>
                  </div>
                </div>
                <div class="info-banner">{tr('onboardingFindCodexBody')}</div>
              {:else if onboardingStep === 1}
                {#if codexAuthCheck && codexAuthCheck.status !== 'ok'}
                  <div class="error-banner" role="alert">
                    <div>
                      <h3><span aria-hidden="true">✕</span> {tr('errorLoginTitle')}</h3>
                      <p>{codexAuthCheck.detail}</p>
                    </div>
                    <div class="view-actions">
                      <button class="btn small primary" onclick={rescanProviders}>{tr('errorRetry')}</button>
                    </div>
                  </div>
                {:else}
                  <div class="panel-card">
                    <div class="kv"><span class="mono">codex_auth</span><strong style="color:var(--ok)">{codexAuthCheck ? `✓ ${codexAuthCheck.detail}` : tr('notCheckedYet')}</strong></div>
                    <div class="kv"><span>{tr('authSource')}</span><strong>{tr('authSourceOfficial')}</strong></div>
                  </div>
                {/if}
                <div class="info-banner mono">$ codex login</div>
              {:else if onboardingStep === 2}
                {#if snap.providers.length === 0}
                  <div class="panel-card">
                    <p class="muted" style="margin:0">{tr('providersEmpty')}</p>
                    <div class="chips"><button class="btn small" onclick={() => bridge.refreshProviders?.()}>{tr('providersRefresh')}</button></div>
                  </div>
                {:else}
                  <div class="panel-card">
                    {#each snap.providers as provider (provider.id)}
                      {@const authenticatedModes = provider.modes.filter((m) => m.authenticated === true).length}
                      <div class="kv">
                        <span>{provider.name} · {provider.category}</span>
                        <strong style={provider.connected ? 'color:var(--ok)' : ''} class={provider.connected ? '' : 'muted'}>
                          {provider.connected ? tr('providerConnected') : provider.installed ? tr('providerInstalled') : tr('providerNotInstalled')}{#if authenticatedModes > 0} · {tr('providerAuthenticated')}{/if}
                        </strong>
                      </div>
                    {/each}
                    <div class="chips">
                      <span class="pill">{tr('providersConnectedCount', { connected: connectedProviders, total: snap.providers.length })}</span>
                      <span class="pill">{tr('providerInstalled')}: {installedProviders}</span>
                      <button class="btn small" onclick={openProvidersSettings}>{tr('providersOpenSettings')}</button>
                    </div>
                  </div>
                {/if}
                <div class="info-banner">{tr('onboardingProvidersBody')}</div>
              {:else if onboardingStep === 3}
                <div class="panel-card">
                  <div class="kv"><span>{tr('benchmarkStatus')}</span><strong class="muted">{connectedProviders > 0 ? tr('benchmarkProvidersConnected', { n: connectedProviders }) : tr('benchmarkNeedsConnection')}</strong></div>
                </div>
                <div class="info-banner">{tr('onboardingBenchmarkBody')}</div>
              {:else}
                <div class="panel-card">
                  <div class="kv"><span>{tr('securityProfile')}</span><strong>{snap.settings.securityProfile}</strong></div>
                  <div class="kv"><span>{tr('securityNetwork')}</span><strong>{snap.settings.networkPolicy}</strong></div>
                  <div class="kv"><span>Approvals</span><strong>session {snap.settings.sessionMinutes} min</strong></div>
                  <div class="kv"><span>Reserve</span><strong>{snap.settings.reservePct}%</strong></div>
                </div>
                <div class="info-banner">{tr('onboardingSecurityBody')}</div>
              {/if}

              <div class="onboarding-actions">
                <div class="view-actions">
                  {#if onboardingStep > 0}
                    <button class="btn" onclick={() => (onboardingStep -= 1)}>← {tr('onboardingBack')}</button>
                  {/if}
                  <button class="btn ghost" onclick={() => { showOnboarding = false; openView('workspace'); }}>{tr('onboardingSkip')}</button>
                </div>
                <div class="view-actions">
                  {#if onboardingStep < ONBOARDING_STEPS.length - 1}
                    <button class="btn primary" onclick={() => (onboardingStep += 1)}>{tr('onboardingNext')} →</button>
                  {:else}
                    <button class="btn primary" onclick={finishOnboarding}>{tr('onboardingFinish')}</button>
                  {/if}
                </div>
              </div>
            </section>
          </div>
        {:else if view === 'stats'}
          <div class="view-head">
            <div>
              <h1>{tr('statsTitle')}</h1>
              <p>{tr('statsSubtitle')}</p>
            </div>
            <div class="view-actions">
              <select class="select" aria-label={tr('statsFilterModel')} bind:value={statsFilterModel}>
                <option value="all">{tr('statsAllModels')}</option>
                {#each statsModels as m}<option value={m}>{m}</option>{/each}
              </select>
              <button class="btn small" onclick={() => exportStats('json')}>{tr('statsExport')}</button>
              <button class="btn small" onclick={() => exportStats('csv')}>{tr('statsExportCsv')}</button>
            </div>
          </div>
          <div class="stat-grid">
            <div class="stat-card">
              <span class="stat-label">{tr('statsSavings')}</span>
              <span class="stat-value">{fmt.formatPct(snap.stats.savings.savedPct)}%</span>
              <span class="muted">{tr('statsSaved', { pct: fmt.formatPct(snap.stats.savings.savedPct) })} vs always-high</span>
              <span class="muted">{tr('statsCoverage', { covered: snap.stats.savings.turnsWithCostData, total: snap.stats.savings.totalTurns, pct: Math.round(snap.stats.savings.coverageRatio * 100) })}</span>
            </div>
            <div class="stat-card">
              <span class="stat-label">{tr('statsActual')}</span>
              <span class="stat-value">{fmt.formatPct(snap.stats.savings.actualCostPct)}%</span>
              <span class="muted">{tr('statsBaseline')}: {fmt.formatPct(snap.stats.savings.baselineCostPct)}%</span>
              <span class="muted">{snap.stats.savings.measuredTurns} measured · {snap.stats.savings.estimatedTurns} estimated</span>
            </div>
            <div class="stat-card">
              <span class="stat-label">{tr('statsTrend')}</span>
              <div class="trend-chart" aria-label={tr('statsTrend')}>
                {#each snap.stats.trend as pt}
                  <div class="trend-col" title={`${pt.label}: baseline ${pt.baselinePct}% / actual ${pt.actualPct}%`}>
                    <div class="trend-bars">
                      <div class="trend-bar" style={`height:${(pt.baselinePct / 70) * 100}%`}></div>
                      <div class="trend-bar actual" style={`height:${(pt.actualPct / 70) * 100}%`}></div>
                    </div>
                    <span class="trend-label">{pt.label}</span>
                  </div>
                {/each}
              </div>
              <div class="legend"><span><i></i>{tr('statsBaseline')}</span><span><i class="actual"></i>{tr('statsActual')}</span></div>
            </div>
          </div>
          <h2 style="font-size:13px;margin:12px 0 6px">{tr('statsByModel')}</h2>
          <div class="table-wrap">
            <table class="data">
              <thead>
                <tr><th>{tr('statsProvider')}</th><th>{tr('statsModel')}</th><th>{tr('tier')}</th><th>{tr('statsTaskType')}</th><th class="num">{tr('statsTurns')}</th><th class="num">{tr('statsSuccess')}</th><th class="num">{tr('statsAvgCost')}</th><th class="num">Total %</th></tr>
              </thead>
              <tbody>
                {#each visibleStatsRows as row}
                  <tr>
                    <td>{row.provider}</td>
                    <td class="mono">{row.model}</td>
                    <td><span class="pill violet">{row.tier}</span></td>
                    <td>{row.taskType}</td>
                    <td class="num">{row.turns}</td>
                    <td class="num" style={row.successRate < 0.8 ? 'color:var(--warn)' : ''}>{fmt.formatPct(row.successRate * 100)}%</td>
                    <td class="num">{fmt.formatPct(row.avgCostPct)}%</td>
                    <td class="num">{fmt.formatPct(row.totalCostPct)}%</td>
                  </tr>
                {:else}
                  <tr><td colspan="8" class="muted">{tr('statsNoRows')}</td></tr>
                {/each}
              </tbody>
            </table>
          </div>
          <div class="info-banner" style="margin-top:10px"><strong>{tr('statsMethodology')}:</strong> {snap.stats.savings.methodology}</div>
          {#if exportNote}<p class="muted" role="status">{exportNote}</p>{/if}
        {:else if view === 'decisions'}
          <div class="view-head">
            <div>
              <h1>{tr('decisionsTitle')}</h1>
              <p>{tr('decisionsSubtitle')}</p>
            </div>
            <div class="view-actions">
              <label class="check-row"><input type="checkbox" bind:checked={decisionsFilterWrong} /> {tr('decisionsFilterWrong')}</label>
            </div>
          </div>
          <div style="display:grid;gap:9px">
            {#each filteredDecisions as d (d.id)}
              <article class="decision-card" class:wrong={d.wrong} aria-label={d.goal}>
                <div class="decision-head">
                  <div>
                    <div class="decision-title">{d.goal}</div>
                    <div class="decision-meta">
                      <span class="mono">{d.provider}/{d.model}</span>
                      <span class="pill">{d.effort}</span>
                      <span class="pill violet">{d.tier}</span>
                      <span class="pill {d.outcome === 'success' ? 'ok' : d.outcome === 'failed' ? 'err' : 'warn'}">{d.outcome === 'success' ? '✓ ' + tr('statusCompleted') : d.outcome === 'failed' ? '✕ ' + tr('statusFailed') : '◷ ' + tr('approvalPending')}</span>
                      {#if d.wrong}<span class="pill err">⚑ {tr('decisionsWrongFlag')}</span>{/if}
                      <span class="muted mono">{d.id} · {new Date(d.createdAt).toLocaleTimeString()}</span>
                    </div>
                  </div>
                  <div class="view-actions">
                    <span class="pill">{tr('decisionsConfidence')} {Math.round(d.confidence * 100)}%</span>
                    <span class="pill accent">{tr('estCost')} {fmt.formatRange(d.estLowPct, d.estHighPct)}</span>
                  </div>
                </div>
                <div style="font-size:12px;color:var(--text-2)"><strong class="muted">{tr('decisionsReason')}:</strong> {d.reason}</div>
                {#if d.error}<div class="agent-error"><span aria-hidden="true">✕</span> {d.error}</div>{/if}
                <div class="chips">
                  <button class="btn small ghost" aria-expanded={expandedDecisionId === d.id} onclick={() => (expandedDecisionId = expandedDecisionId === d.id ? null : d.id)}>{expandedDecisionId === d.id ? tr('hideWhy') : tr('why')}</button>
                  <button class="btn small" class:danger={!d.wrong} onclick={() => bridge.markDecisionWrong(d.id, !d.wrong)}>{d.wrong ? tr('decisionsMarkedWrong') : '⚑ ' + tr('decisionsMarkWrong')}</button>
                </div>
                {#if expandedDecisionId === d.id}
                  <div class="why-box">
                    <strong>{tr('decisionsTrace')}</strong>
                    <div class="thread-meta">{tr('decisionsRules')}</div>
                    <div class="rules-list">
                      {#each d.rules as r}<div class="rule-item"><strong>{r.rule}:</strong> {r.detail}</div>{/each}
                    </div>
                    <div class="thread-meta">{tr('decisionsLimits')}</div>
                    <div class="chips">
                      <span class="pill">pressure {d.limits.pressure}</span>
                      <span class="pill">tightest {fmt.formatPct(d.limits.tightestRemainingPct)}%</span>
                      {#if d.limits.weeklyRemainingPct !== undefined}<span class="pill">weekly {fmt.formatPct(d.limits.weeklyRemainingPct)}%</span>{/if}
                      {#if d.limits.reserveActive}<span class="pill warn">reserve active</span>{/if}
                      {#if d.limits.critical}<span class="pill err">critical</span>{/if}
                      {#if d.limits.hardStop}<span class="pill err">hard stop</span>{/if}
                    </div>
                    <div class="thread-meta">{tr('decisionsCandidates')}</div>
                    <div class="table-wrap">
                      <table class="data">
                        <thead><tr><th>{tr('statsModel')}</th><th>{tr('tier')}</th><th>{tr('statusBarChecks')}</th><th class="num">Score</th><th>Rejected reason</th></tr></thead>
                        <tbody>
                          {#each d.candidates as c}
                            <tr>
                              <td class="mono">{c.provider}/{c.model}</td>
                              <td>{c.tier}</td>
                              <td>{c.eligible ? '✓ eligible' : '✕ ineligible'}</td>
                              <td class="num">{c.score.toFixed(1)}</td>
                              <td class="muted">{c.rejectedReason ?? '—'}</td>
                            </tr>
                          {/each}
                        </tbody>
                      </table>
                    </div>
                    {#if d.alternatives.length > 0}
                      <div class="thread-meta">{tr('decisionsAlternatives')}</div>
                      <div class="chips">
                        {#each d.alternatives as a}<span class="chip">{a.provider}/{a.model} {a.tier} · score {a.score.toFixed(1)} · {fmt.formatPct(a.estCostPct)}%</span>{/each}
                      </div>
                    {/if}
                    <div class="thread-meta">{tr('decisionsBandit')}: {d.bandit.fired ? 'fired' : 'not fired'} — {d.bandit.reason}</div>
                    {#if d.hysteresis}
                      <div class="rule-item">{tr('decisionsHysteresis')}: kept_current={d.hysteresis.keptCurrent} · current {d.hysteresis.currentScore.toFixed(2)} vs challenger {d.hysteresis.challengerScore.toFixed(2)} · margin {d.hysteresis.margin}</div>
                    {/if}
                  </div>
                {/if}
              </article>
            {:else}
              <div class="empty"><h2>{tr('decisionsNoRows')}</h2><p>{tr('decisionsSubtitle')}</p></div>
            {/each}
          </div>
        {:else if view === 'diagnostics'}
          <div class="view-head">
            <div>
              <h1>{tr('diagnosticsTitle')}</h1>
              <p>{tr('diagnosticsSubtitle')}</p>
            </div>
            <div class="view-actions">
              <button class="btn primary" onclick={() => bridge.runDoctor()}>{tr('diagnosticsRun')}</button>
              <button class="btn" onclick={copyDiagnostics}>{diagnosticsCopied ? '✓ ' + tr('diagnosticsCopied') : tr('diagnosticsCopy')}</button>
            </div>
          </div>
          <div class="stat-grid">
            <div class="stat-card">
              <span class="stat-label">{tr('diagnosticsConfig')}</span>
              <span class="stat-value" style={`color:${snap.doctor.status === 'ok' ? 'var(--ok)' : snap.doctor.status === 'fail' ? 'var(--err)' : 'var(--warn)'}`}>{snap.doctor.status.toUpperCase()}</span>
              <span class="muted">{snap.doctor.checks.length > 0 ? (snap.doctor.auditOk ? '✓ ' + tr('diagnosticsAudit') + ' verified' : '✕ ' + tr('diagnosticsAudit')) : tr('notCheckedYet')}</span>
            </div>
            <div class="stat-card">
              <span class="stat-label">{tr('diagnosticsMetrics')}</span>
              <div class="kv"><span>{tr('diagnosticsLatency')}</span><strong>{snap.doctor.metrics.routingLatencyMs} ms</strong></div>
              <div class="kv"><span>{tr('diagnosticsEventLag')}</span><strong>{snap.doctor.metrics.eventLagMs} ms</strong></div>
              <div class="kv"><span>{tr('diagnosticsQueueDepth')}</span><strong>{snap.doctor.metrics.queueDepth}</strong></div>
            </div>
            <div class="stat-card">
              <span class="stat-label">{tr('diagnosticsVersions')}</span>
              <div class="kv"><span>HiveRoute</span><strong>{snap.doctor.versions.hive || '—'}{#if snap.doctor.versions.protocol} · protocol {snap.doctor.versions.protocol}{/if}</strong></div>
              <div class="kv"><span>Codex</span><strong>{snap.doctor.versions.codex || '—'}</strong></div>
              <div class="kv"><span>Git / Node</span><strong>{snap.doctor.versions.git || '—'} · {snap.doctor.versions.node || '—'}</strong></div>
            </div>
          </div>
          <div class="table-wrap" style="margin-bottom:10px">
            <table class="data">
              <thead><tr><th>{tr('diagnosticsChecks')}</th><th>Status</th><th>Detail</th></tr></thead>
              <tbody>
                {#each snap.doctor.checks as c}
                  <tr>
                    <td class="mono">{c.name}</td>
                    <td><span class="pill {c.status === 'ok' ? 'ok' : c.status === 'warn' ? 'warn' : 'err'}">{c.status === 'ok' ? '✓ ' + tr('diagnosticsOk') : c.status === 'warn' ? '! ' + tr('diagnosticsWarn') : '✕ ' + tr('diagnosticsFail')}</span></td>
                    <td>{c.detail}</td>
                  </tr>
                {:else}
                  <tr><td colspan="3" class="muted">{tr('notCheckedYet')}</td></tr>
                {/each}
              </tbody>
            </table>
          </div>
          <div class="setting-block">
            <h3>{tr('diagnosticsVersions')} & paths</h3>
            <div class="kv"><span>{tr('diagnosticsDataDir')}</span><strong>{snap.doctor.paths.dataDir || '—'}</strong></div>
            <div class="kv"><span>{tr('diagnosticsDbPath')}</span><strong>{snap.doctor.paths.dbPath || '—'}</strong></div>
            <div class="kv"><span>{tr('diagnosticsConfig')}</span><strong>{snap.doctor.paths.configPath || '—'}</strong></div>
            <div class="kv"><span>Snapshots</span><strong>{snap.doctor.paths.snapshots || '—'}</strong></div>
          </div>
          <div class="setting-block" style="margin-top:10px">
            <h3>{tr('diagnosticsHealth')}</h3>
            {#if snap.providers.length === 0}
              <p class="muted" style="margin:0">{tr('providersEmpty')}</p>
              <button class="btn small" onclick={() => bridge.refreshProviders?.()}>{tr('providersRefresh')}</button>
            {:else}
              {#each snap.providers as provider (provider.id)}
                <div class="kv">
                  <span>{provider.name} · {provider.category}</span>
                  <strong style={provider.connected ? 'color:var(--ok)' : ''} class={provider.connected ? '' : 'muted'}>
                    {provider.connected ? `✓ ${tr('providerConnected')}` : provider.installed ? tr('providerInstalled') : tr('providerNotInstalled')}
                  </strong>
                </div>
              {/each}
            {/if}
          </div>
          <div style="margin-top:10px">
            <GitHubUpdates bridge={bridge} tr={tr} update={snap.update} currentVersion={snap.doctor.versions.hive} />
          </div>
        {:else if view === 'providers'}
          <div class="view-head">
            <div>
              <h1>{tr('providersTitle')}</h1>
              <p>{tr('providersSubtitle')}</p>
            </div>
          </div>
          <div class="settings-grid">
            <ProvidersPanel providers={snap.providers} {bridge} {tr} allowPaidApi={settingsDraft.allowPaidApi} />
            <GitHubUpdates bridge={bridge} tr={tr} update={snap.update} currentVersion={snap.doctor.versions.hive} />
          </div>
        {:else if view === 'settings'}
          <div class="view-head">
            <div>
              <h1>{tr('settingsTitle')}</h1>
              <p>{tr('settingsSubtitle')}</p>
            </div>
            <div class="view-actions">
              <button class="btn primary" onclick={saveSettings}>{tr('settingsSave')}</button>
            </div>
          </div>
          <div class="settings-grid">
            <ProvidersPanel providers={snap.providers} {bridge} {tr} allowPaidApi={settingsDraft.allowPaidApi} />

            <section class="setting-block">
              <h3>⇄ {tr('settingsProviders')} · {tr('settingsBudgets')}</h3>
              <div class="check-row"><input type="checkbox" bind:checked={settingsDraft.allowPaidApi} id="set-paid" /><label for="set-paid">{tr('fallbackPaid')}</label></div>
              <div class="field-grid">
                <label class="field">Default mode
                  <select class="select" value={settingsDraft.mode} onchange={(e) => setDraft('mode', e.currentTarget.value as RoutingMode)}>
                    <option value="cost">{tr('modeCost')}</option>
                    <option value="balanced">{tr('modeBalanced')}</option>
                    <option value="quality">{tr('modeQuality')}</option>
                  </select>
                </label>
                <label class="field">Exploration rate (≤ 0.05)
                  <input class="input" type="number" min="0" max="0.05" step="0.01" value={settingsDraft.explorationRate} oninput={(e) => setDraft('explorationRate', Number(e.currentTarget.value))} />
                </label>
              </div>
            </section>

            <section class="setting-block">
              <h3>⚑ {tr('settingsRoles')}</h3>
              <div class="table-wrap">
                <table class="data">
                  <thead><tr><th>{tr('role')}</th><th>{tr('model')}</th><th>{tr('effort')}</th><th>Permissions</th></tr></thead>
                  <tbody>
                    {#each settingsRoleNames as role}
                      <tr>
                        <td class="mono">{roleLabel(role)}</td>
                        <td>
                          <select class="select" aria-label={`${role} model`} value={settingsDraft.roles[role].model} onchange={(e) => updateRole(role, 'model', e.currentTarget.value)}>
                            <option value="auto">{tr('auto')}</option>
                            <option value="runtime-deep">runtime-deep</option>
                            <option value="runtime-fast">runtime-fast</option>
                            <option value="qwen2.5-coder-14b">qwen2.5-coder-14b</option>
                          </select>
                        </td>
                        <td>
                          <select class="select" aria-label={`${role} effort`} value={settingsDraft.roles[role].effort} onchange={(e) => updateRole(role, 'effort', e.currentTarget.value)}>
                            <option value="low">low</option><option value="medium">medium</option><option value="high">high</option>
                          </select>
                        </td>
                        <td>
                          <select class="select" aria-label={`${role} permissions`} value={settingsDraft.roles[role].permissions} onchange={(e) => updateRole(role, 'permissions', e.currentTarget.value)}>
                            <option value="read-only">read-only</option><option value="workspace-write">workspace-write</option><option value="full-access">full-access</option>
                          </select>
                        </td>
                      </tr>
                    {/each}
                  </tbody>
                </table>
              </div>
            </section>

            <section class="setting-block">
              <h3>◎ {tr('settingsRouter')} & {tr('settingsBudgets')}</h3>
              <div class="field-grid">
                <label class="field">Low limit % <input class="input" type="number" value={settingsDraft.lowLimitPct} oninput={(e) => setDraft('lowLimitPct', Number(e.currentTarget.value))} /></label>
                <label class="field">Critical limit % <input class="input" type="number" value={settingsDraft.criticalLimitPct} oninput={(e) => setDraft('criticalLimitPct', Number(e.currentTarget.value))} /></label>
                <label class="field">Hard stop % <input class="input" type="number" value={settingsDraft.hardStopPct} oninput={(e) => setDraft('hardStopPct', Number(e.currentTarget.value))} /></label>
                <label class="field">Reserve % <input class="input" type="number" value={settingsDraft.reservePct} oninput={(e) => setDraft('reservePct', Number(e.currentTarget.value))} /></label>
              </div>
              <div class="thread-meta">{tr('settingsFallback')}</div>
              <div class="chips">
                {#each settingsDraft.fallback as f, i}
                  <label class="check-row pill" style="padding:4px 8px"><input type="checkbox" checked={f.enabled} onchange={() => toggleFallback(i)} /> {f.label}</label>
                {/each}
              </div>
            </section>

            <section class="setting-block">
              <h3>⛨ {tr('settingsSecurity')}</h3>
              <div class="field-grid">
                <label class="field">Permission profile
                  <select class="select" value={settingsDraft.securityProfile} onchange={(e) => setDraft('securityProfile', e.currentTarget.value as SettingsUi['securityProfile'])}>
                    <option value="read-only">read-only</option>
                    <option value="workspace-write">workspace-write (default)</option>
                    <option value="full-access">full-access (explicit warning)</option>
                  </select>
                </label>
                <label class="field">{tr('securityNetwork')}
                  <select class="select" value={settingsDraft.networkPolicy} onchange={(e) => setDraft('networkPolicy', e.currentTarget.value as SettingsUi['networkPolicy'])}>
                    <option value="deny">deny</option>
                    <option value="allowlist">allowlist</option>
                  </select>
                </label>
                <label class="field">{tr('securitySessionMinutes')}
                  <input class="input" type="number" min="1" max="1440" value={settingsDraft.sessionMinutes} oninput={(e) => setDraft('sessionMinutes', Number(e.currentTarget.value))} />
                </label>
              </div>
              <label class="check-row"><input type="checkbox" bind:checked={settingsDraft.blockSecrets} /> {tr('securityBlockSecrets')}</label>
              <label class="check-row"><input type="checkbox" bind:checked={settingsDraft.autoAllowReadOnly} /> {tr('securityAutoAllow')}</label>
              <div class="field-grid">
                <label class="field">Deny patterns (one per line)
                  <textarea class="textarea" rows="2" value={settingsDraft.commandPolicy.deny.join('\n')} onchange={(e) => setPolicy('deny', e.currentTarget.value)}></textarea>
                </label>
                <label class="field">Ask patterns (one per line)
                  <textarea class="textarea" rows="2" value={settingsDraft.commandPolicy.ask.join('\n')} onchange={(e) => setPolicy('ask', e.currentTarget.value)}></textarea>
                </label>
                <label class="field">Allow patterns (one per line)
                  <textarea class="textarea" rows="2" value={settingsDraft.commandPolicy.allow.join('\n')} onchange={(e) => setPolicy('allow', e.currentTarget.value)}></textarea>
                </label>
              </div>
            </section>

            <section class="setting-block">
              <h3>⚓ {tr('settingsMcp')} & {tr('settingsHooks')}</h3>
              {#each settingsDraft.mcpServers as m, i}
                <div class="kv">
                  <span class="mono">{m.name} · {m.transport}</span>
                  <span>
                    <span class="pill {m.health === 'ok' ? 'ok' : 'err'}">{m.health === 'ok' ? '✓ healthy' : '✕ missing'}</span>
                    <label class="check-row" style="display:inline-flex;margin-left:6px"><input type="checkbox" aria-label={`Enable ${m.name}`} checked={m.enabled} onchange={() => toggleMcp(i)} /> enabled</label>
                  </span>
                </div>
              {/each}
              <div class="field-grid">
                <label class="field">pre_task <input class="input mono" value={settingsDraft.hooks.preTask} oninput={(e) => setHook('preTask', e.currentTarget.value)} /></label>
                <label class="field">post_turn <input class="input mono" value={settingsDraft.hooks.postTurn} oninput={(e) => setHook('postTurn', e.currentTarget.value)} /></label>
                <label class="field">on_failure <input class="input mono" value={settingsDraft.hooks.onFailure} oninput={(e) => setHook('onFailure', e.currentTarget.value)} /></label>
                <label class="field">on_limit <input class="input mono" value={settingsDraft.hooks.onLimit} oninput={(e) => setHook('onLimit', e.currentTarget.value)} /></label>
                <label class="field">on_switch <input class="input mono" value={settingsDraft.hooks.onSwitch} oninput={(e) => setHook('onSwitch', e.currentTarget.value)} /></label>
              </div>
            </section>

            <section class="setting-block">
              <h3>◐ {tr('settingsI18n')} · {tr('settingsHotkeys')} · {tr('settingsNotifications')}</h3>
              <div class="field-grid">
                <label class="field">{tr('language')}
                  <select class="select" value={settingsDraft.language} onchange={(e) => setDraft('language', e.currentTarget.value as SettingsUi['language'])}>
                    <option value="en">{tr('english')}</option>
                    <option value="ru">{tr('russian')}</option>
                  </select>
                </label>
                <label class="field">{tr('theme')}
                  <select class="select" value={settingsDraft.theme} onchange={(e) => { setDraft('theme', e.currentTarget.value as SettingsUi['theme']); applyTheme(document, e.currentTarget.value as SettingsUi['theme'], get(prefersDark)); }}>
                    <option value="dark">{tr('themeDark')}</option>
                    <option value="light">{tr('themeLight')}</option>
                    <option value="system">{tr('themeSystem')}</option>
                  </select>
                </label>
                <label class="field">{tr('storageRetention')}
                  <input class="input" type="number" min="1" value={settingsDraft.retentionDays} oninput={(e) => setDraft('retentionDays', Number(e.currentTarget.value))} />
                </label>
                <label class="field">{tr('storageQuota')} (MB)
                  <input class="input" type="number" min="32" value={settingsDraft.artifactQuotaMb} oninput={(e) => setDraft('artifactQuotaMb', Number(e.currentTarget.value))} />
                </label>
              </div>
              <label class="check-row"><input type="checkbox" bind:checked={settingsDraft.notifications} /> {tr('settingsNotifications')}</label>
              <label class="check-row"><input type="checkbox" bind:checked={settingsDraft.tray} /> Tray icon &amp; background swarm</label>
              <div class="info-banner">{tr('hotkeysNote')}</div>
              <p class="muted" style="margin:0;font-size:11px">{tr('settingsNote')}</p>
            </section>

            <GitHubUpdates bridge={bridge} tr={tr} update={snap.update} currentVersion={snap.doctor.versions.hive} />
          </div>
        {/if}
      </div>

      <!-- Composer (workspace only) -->
      {#if view === 'workspace'}
        <form class="composer" aria-label="Task composer" onsubmit={(e) => { e.preventDefault(); handleRun(); }}>
          <div class="composer-box">
            {#if attachments.length > 0}
              <div class="chips">
                {#each attachments as att}
                  <span class="pill {att.warning ? 'warn' : 'info'}"><span aria-hidden="true">{att.warning ? '⚠' : '▣'}</span> {att.name} · {Math.max(1, Math.round(att.sizeBytes / 1024))} KB <button type="button" class="btn ghost small" style="padding:0 3px" aria-label={`Remove ${att.name}`} onclick={() => removeAttachment(att.id)}>×</button></span>
                {/each}
              </div>
            {/if}
            <textarea id="composer-goal" class="goal" rows="2" placeholder={tr('composerPlaceholder')} aria-label={tr('composerPlaceholder')} bind:value={goal} onkeydown={handleComposerKey}></textarea>
            <div class="composer-controls">
              <label class="control"><span>{tr('project')}</span>
                <select class="select" aria-label={tr('project')} value={snap.activeProjectId}>
                  {#if snap.projects.length === 0}<option value="">{tr('noProject')}</option>{/if}
                  {#each snap.projects as p}<option value={p.id}>{p.name}</option>{/each}
                </select>
              </label>
              {#if activeProject?.branch}<span class="chip">{activeProject.branch}</span>{/if}
              <label class="control"><span>{tr('model')}</span>
                <select class="select" aria-label={tr('model')} bind:value={modelChoice}>
                  <option value="auto">{tr('auto')}</option>
                  <option value="runtime-deep">runtime-deep (high/medium)</option>
                  <option value="runtime-fast">runtime-fast (low)</option>
                  <option value="qwen2.5-coder-14b">local · qwen2.5-coder-14b</option>
                </select>
              </label>
              <label class="control"><span>{tr('effort')}</span>
                <select class="select" aria-label={tr('effort')} bind:value={effortChoice}>
                  <option value="auto">{tr('auto')}</option>
                  <option value="low">{tr('effortLow')}</option>
                  <option value="medium">{tr('effortMedium')}</option>
                  <option value="high">{tr('effortHigh')}</option>
                </select>
              </label>
              <label class="control"><span>{tr('mode')}</span>
                <select class="select" aria-label={tr('mode')} bind:value={mode}>
                  <option value="cost">{tr('modeCost')}</option>
                  <option value="balanced">{tr('modeBalanced')}</option>
                  <option value="quality">{tr('modeQuality')}</option>
                </select>
              </label>
              <label class="control"><span>{tr('budget')}</span>
                <input class="input budget" type="number" min="0" step="0.5" placeholder="—" aria-label={tr('budget')} bind:value={budget} />
              </label>
              <select class="select" aria-label="Recipe" bind:value={recipeChoice}>
                <option value="auto">auto / generic</option>
                <option value="bugfix">bugfix</option>
                <option value="feature-tests">feature-tests</option>
                <option value="security-audit">security-audit</option>
                <option value="refactor-module">refactor-module</option>
              </select>
              <label class="check-row"><input type="checkbox" bind:checked={urgent} /> {tr('urgent')}</label>
              <label class="btn small" style="cursor:pointer">
                <span aria-hidden="true">▣</span> {tr('attach')}
                <input type="file" accept="image/png,image/jpeg,image/webp" style="display:none" aria-label={tr('attach')} onchange={onFileAttach} />
              </label>
            </div>
          </div>
          <div class="composer-bottom">
            <div class="router-line" aria-live="polite">
              <span class="pill accent">{tr('routerEstimate')}</span>
              <span class="mono accent" data-testid="router-preview">{routerPreview}</span>
            </div>
            <div class="view-actions">
              <span class="muted hide-sm" style="font-size:10.5px">{tr('composerHint')}</span>
              <button type="button" class="btn" onclick={handlePreview} disabled={activeTaskCount > 0 && !goal.trim()}>{tr('previewPlan')}</button>
              <button type="submit" class="btn primary" disabled={!goal.trim()}>{tr('run')}</button>
            </div>
          </div>
        </form>
      {/if}
    </main>

    <!-- Right panel -->
    {#if !rightCollapsed}
      <aside class="rightbar" class:mobile-open={mobileRightOpen} aria-label={tr('rightPanel')}>
        <div class="side-title" style="padding:7px 9px 0;margin:0">
          <span>{tr('rightPanel')}</span>
          <button class="btn ghost small" aria-label="Collapse right panel" onclick={() => { rightCollapsed = true; mobileRightOpen = false; }}>›</button>
        </div>
        <div class="right-tabs" role="tablist" aria-label={tr('rightPanel')}>
          {#each [['diff', 'tabDiff'], ['approvals', 'tabApprovals'], ['router', 'tabRouter'], ['context', 'tabContext'], ['memory', 'tabMemory'], ['artifacts', 'tabArtifacts']] as [tab, key]}
            <button class="right-tab" class:active={rightTab === tab} role="tab" aria-selected={rightTab === tab} onclick={() => (rightTab = tab as RightTab)}>
              {tr(key)}{#if tab === 'approvals' && pendingApprovals.length > 0} <span class="pill warn">{pendingApprovals.length}</span>{/if}
            </button>
          {/each}
        </div>
        <div class="right-body">
          {#if rightTab === 'diff'}
            {#if activeDiffApproval?.diff}
              <div class="panel-card">
                <h3>{activeDiffApproval.summary}</h3>
                <div class="diff" role="code" aria-label="Diff preview">
                  {#each activeDiffApproval.diff as line}
                    <div class="diff-line {line.kind}">{line.kind === 'add' ? '+' : line.kind === 'del' ? '-' : ' '} {line.text}</div>
                  {/each}
                </div>
                <div class="thread-meta">Task {activeDiffApproval.taskId} · risk: {tr(riskKey(activeDiffApproval.risk))}</div>
              </div>
            {:else}
              <div class="panel-card"><p class="muted" style="margin:0">{tr('diffEmpty')}</p></div>
            {/if}
            <div class="panel-card">
              <h3>{tr('blackboard')}</h3>
              {#each snap.blackboard.slice(0, 5) as fact}<div class="memory-fact">{fact}</div>{/each}
            </div>
          {:else if rightTab === 'approvals'}
            {#if pendingApprovals.length === 0}
              <div class="panel-card"><p class="muted" style="margin:0">{tr('noApprovals')}</p></div>
            {:else}
              {#each pendingApprovals as apr (apr.id)}
                <div class="panel-card" style="border-color:color-mix(in srgb, var(--warn) 40%, var(--line-2))">
                  <div style="display:flex;justify-content:space-between;gap:8px;align-items:flex-start">
                    <h3>{apr.summary}</h3>
                    <span class="pill {apr.risk === 'outside_project' || apr.risk === 'network' ? 'err' : apr.risk === 'write' ? 'warn' : 'info'}" title={tr('risk')}>
                      <span aria-hidden="true">{riskIcon(apr.risk)}</span> {tr(riskKey(apr.risk))}
                    </span>
                  </div>
                  <div class="chips">
                    <span class="chip">{tr(kindKey(apr.kind))}</span>
                    <span class="chip">task {apr.taskId}</span>
                    {#if apr.expiresInSecs}<span class="chip">expires in {Math.floor(apr.expiresInSecs / 60)}m</span>{/if}
                  </div>
                  {#if apr.command}<div class="rule-item">$ {apr.command}</div>{/if}
                  {#if apr.diff?.length}
                    <div class="diff" style="max-height:150px">
                      {#each apr.diff.slice(0, 10) as line}
                        <div class="diff-line {line.kind}">{line.kind === 'add' ? '+' : line.kind === 'del' ? '-' : ' '} {line.text}</div>
                      {/each}
                    </div>
                  {/if}
                  <details><summary class="muted" style="cursor:pointer;font-size:11px">{tr('details') ?? 'Details'}</summary><pre class="rule-item" style="white-space:pre-wrap;margin:6px 0 0">{apr.details}</pre></details>
                  <div class="view-actions">
                    <button class="btn small primary" onclick={() => decideApproval(apr.id, 'allow')}>{tr('approve')} <span class="muted">(A)</span></button>
                    <button class="btn small" onclick={() => decideApproval(apr.id, 'session')}>{tr('allowSession')}</button>
                    <button class="btn small danger" onclick={() => decideApproval(apr.id, 'deny')}>{tr('deny')} <span class="muted">(D)</span></button>
                  </div>
                </div>
              {/each}
            {/if}
            <div class="panel-card">
              <h3>Recent decisions</h3>
              {#each snap.approvals.filter((a) => a.status !== 'pending').slice(0, 4) as apr (apr.id)}
                <div class="memory-fact">
                  <div style="display:flex;justify-content:space-between;gap:8px">
                    <span>{apr.summary}</span>
                    <span class="pill {apr.status === 'denied' ? 'err' : 'ok'}">{approvalStatusLabel(apr.status)}</span>
                  </div>
                  <div class="thread-meta">{tr(riskKey(apr.risk))} · {new Date(apr.createdAt).toLocaleTimeString()}</div>
                </div>
              {/each}
            </div>
          {:else if rightTab === 'router'}
            {#if snap.decisions.length === 0}
              <p class="muted">{tr('decisionsNoRows')}</p>
            {:else}
              {@const latest = snap.decisions[0]}
              <div class="panel-card">
                <h3>{latest.provider}/{latest.model} · {latest.tier}</h3>
                <p style="margin:0;font-size:12px;color:var(--text-2)">{latest.reason}</p>
                <div class="kv"><span>{tr('decisionsConfidence')}</span><strong>{Math.round(latest.confidence * 100)}%</strong></div>
                <div class="kv"><span>{tr('estCost')}</span><strong>{fmt.formatRange(latest.estLowPct, latest.estHighPct)}</strong></div>
                {#each latest.rules as r}<div class="rule-item">{r.rule}: {r.detail}</div>{/each}
                <button class="btn small ghost" onclick={() => openDecisionForTask(latest.taskId)}>{tr('decisionsTrace')} →</button>
              </div>
              <div class="panel-card">
                <h3>{tr('routerNotes')}</h3>
                <div class="kv"><span>Required tier</span><strong>{latest.tier}</strong></div>
                <div class="kv"><span>{tr('decisionsLimits')}</span><strong>pressure {latest.limits.pressure}</strong></div>
                <div class="kv"><span>{tr('decisionsBandit')}</span><strong>{latest.bandit.fired ? 'fired' : 'not fired'}</strong></div>
                <div class="thread-meta">{latest.bandit.reason}</div>
              </div>
            {/if}
          {:else if rightTab === 'context'}
            <div class="panel-card">
              <h3>{tr('context')}</h3>
              {#if attachments.length === 0 && !goal.includes('@')}
                <p class="muted" style="margin:0">{tr('contextEmpty')}</p>
              {:else}
                {#each attachments as att}<div class="memory-fact"><span class="chip">▣ {att.name}</span><span class="thread-meta">{Math.max(1, Math.round(att.sizeBytes / 1024))} KB · image · vision model required</span></div>{/each}
                {#each goal.match(/@[\w./:-]+/g) ?? [] as mention}<div class="memory-fact"><span class="chip">{mention}</span><span class="thread-meta">mention · wrapped as untrusted data where applicable</span></div>{/each}
              {/if}
              <div class="kv"><span>Context budget</span><strong>12.4k / 200k tokens</strong></div>
              <div class="progress-track"><div class="progress-fill" style="width:6%"></div></div>
            </div>
            <div class="panel-card">
              <h3>Instructions sources</h3>
              <div class="kv"><span>.hive/instructions.md</span><strong>precedence 1</strong></div>
              <div class="kv"><span>AGENTS.md</span><strong>precedence 2</strong></div>
              <div class="kv"><span>CLAUDE.md</span><strong>precedence 3</strong></div>
            </div>
          {:else if rightTab === 'memory'}
            <div class="panel-card">
              <h3>{tr('projectMemory')}</h3>
              {#if snap.memory.filter((m) => m.confirmed).length === 0}
                <p class="muted" style="margin:0">{tr('noMemory')}</p>
              {/if}
              {#each snap.memory as fact (fact.id)}
                <div class="memory-fact">
                  <div style="display:flex;justify-content:space-between;gap:8px;align-items:flex-start">
                    <span>{fact.text}</span>
                    <span class="pill {fact.confirmed ? 'ok' : 'warn'}">{fact.confirmed ? '✓ ' + tr('factConfirmed') : tr('factSuggested')}</span>
                  </div>
                  <div class="thread-meta">{fact.kind} · source: {fact.source}</div>
                  {#if !fact.confirmed}
                    <div><button class="btn small primary" onclick={() => bridge.confirmMemory(fact.id)}>{tr('confirmMemory')}</button></div>
                  {/if}
                </div>
              {/each}
            </div>
          {:else}
            <div class="panel-card">
              <h3>{tr('artifacts')}</h3>
              {#if snap.artifacts.length === 0}
                <p class="muted" style="margin:0">{tr('artifactsEmpty')}</p>
              {:else}
                {#each snap.artifacts as art (art.id)}
                  <div class="memory-fact" style="display:flex;flex-direction:row;justify-content:space-between;gap:8px;align-items:center">
                    <div>
                      <div style="font-weight:550">{art.kind === 'image' ? '▣' : art.kind === 'diff' ? '±' : '▤'} {art.name}</div>
                      <div class="thread-meta">{art.mime} · {art.sizeLabel}</div>
                    </div>
                    <span class="pill">{art.kind}</span>
                  </div>
                {/each}
              {/if}
            </div>
          {/if}
        </div>
      </aside>
    {:else}
      <aside class="rightbar-collapsed" aria-label="Collapsed inspector">
        <button class="btn ghost small" aria-label="Expand right panel" title="Expand inspector" onclick={() => { rightCollapsed = false; mobileRightOpen = false; }}>‹</button>
        {#if pendingApprovals.length > 0}<span class="pill warn" title={tr('approvalsPending', { n: pendingApprovals.length })}>!</span>{/if}
      </aside>
    {/if}
  </div>

  <!-- ================= Status bar ================= -->
  <footer class="statusbar" aria-label="Status bar">
    <span class="ok">● {tr('local')}</span>
    <span>{tr('statusBarRam', { mb: snap.doctor.metrics.coreRssMb })} core / {snap.doctor.metrics.uiRssMb} MB UI</span>
    <span class="dot-sep"></span>
    <span>{tr('statusBarAgents', { n: activeTaskCount })} · {statusSummary()}</span>
    <span class="dot-sep"></span>
    <span>{tr('statusBarCodex', { version: snap.doctor.versions.codex })}</span>
    <span class="dot-sep"></span>
    <span class="mono">{tr('statusBarGit')}: {activeProject?.branch ?? '—'}</span>
    <span class="dot-sep"></span>
    <span class="ok">✓ {tr('statusBarChecks')}</span>
    <span class="topbar-spacer"></span>
    <span title={tr('shortcutsNote')}>⌘K</span>
    <span class="mono">proto v{snap.doctor.versions.protocol || '—'}</span>
    <span class="mono">{isTauriRuntime() ? 'tauri' : 'preview'}</span>
  </footer>
</div>

<!-- ================= Plan & cost modal ================= -->
{#if planPreview}
  <div class="scrim" role="presentation" onclick={(e) => { if (e.target === e.currentTarget) planPreview = null; }}>
    <div class="modal" role="dialog" aria-modal="true" aria-labelledby="plan-title">
      <div class="modal-head">
        <div>
          <h2 id="plan-title">{tr('planTitle')}</h2>
          <p>{tr('planSubtitle')}</p>
        </div>
        <button class="btn ghost small" aria-label={tr('close')} onclick={() => (planPreview = null)}>✕</button>
      </div>
      <div class="chips">
        <span class="pill accent">{planPreview.recipe}</span>
        <span class="pill">{planPreview.tasks.length} tasks</span>
        <span class="pill info">{tr('planTotal')} {fmt.formatRange(planPreview.totalLowPct, planPreview.totalHighPct)}</span>
        <span class="pill">weekly after ≈ {fmt.formatPct(planPreview.weeklyRemainingAfterPct)}%</span>
      </div>
      <div class="table-wrap">
        <table class="data">
          <thead><tr><th>#</th><th>{tr('role')}</th><th>Task</th><th>{tr('model')}</th><th>{tr('tier')}</th><th>{tr('deps')}</th><th>{tr('claims')}</th><th class="num">{tr('estCost')}</th></tr></thead>
          <tbody>
            {#each planPreview.tasks as pt}
              <tr>
                <td class="mono">{pt.id}</td>
                <td>{roleLabel(pt.role)}</td>
                <td>{pt.title}</td>
                <td class="mono">{pt.provider}/{pt.model} · {pt.effort}</td>
                <td><span class="pill violet">{pt.tier}</span></td>
                <td class="mono">{pt.deps.join(', ') || '—'}</td>
                <td class="mono">{pt.claimedFiles.join(', ') || '—'}</td>
                <td class="num">{fmt.formatRange(pt.estLowPct, pt.estHighPct)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      <div class="thread-meta">Critical path: {planPreview.criticalPath.join(' → ')}</div>
      {#if planPreview.warnings.length === 0}
        <div class="info-banner">✓ {tr('planNoWarnings')}</div>
      {:else}
        <div class="warn-box" role="status">
          <strong>{tr('planWarnings')}</strong>
          {#each planPreview.warnings as w}<div>! {w}</div>{/each}
        </div>
      {/if}
      <div class="modal-actions">
        <button class="btn" onclick={() => (planPreview = null)}>{tr('planCancel')}</button>
        <button class="btn primary" onclick={confirmPlan}>{tr('planConfirm')}</button>
      </div>
    </div>
  </div>
{/if}

<!-- ================= Command palette ================= -->
{#if showPalette}
  <div class="scrim" role="presentation" onclick={(e) => { if (e.target === e.currentTarget) showPalette = false; }}>
    <div class="palette" role="dialog" aria-modal="true" aria-label={tr('commandPalette')}>
      <input placeholder={tr('commandPlaceholder')} aria-label={tr('commandPlaceholder')} bind:value={paletteQuery} onkeydown={paletteKey} />
      <div class="palette-list">
        {#each paletteItems as item (item.id)}
          <button class="palette-item" onclick={() => runPaletteItem(item)}>
            <span>{item.label}</span>
            <span class="hint">{item.hint}</span>
          </button>
        {:else}
          <div class="palette-item muted">{tr('decisionsNoRows')}</div>
        {/each}
      </div>
    </div>
  </div>
{/if}

<!-- ================= Shortcuts overlay ================= -->
{#if showShortcuts}
  <div class="scrim" role="presentation" onclick={(e) => { if (e.target === e.currentTarget) showShortcuts = false; }}>
    <div class="modal narrow" role="dialog" aria-modal="true" aria-label={tr('shortcutsTitle')}>
      <div class="modal-head">
        <h2>{tr('shortcutsTitle')}</h2>
        <button class="btn ghost small" aria-label={tr('close')} onclick={() => (showShortcuts = false)}>✕</button>
      </div>
      <div class="rule-item">{tr('shortcutPalette')}</div>
      <div class="rule-item">{tr('shortcutSend')}</div>
      <div class="rule-item">{tr('shortcutApprovals')}</div>
      <div class="rule-item">{tr('shortcutHelp')}</div>
    </div>
  </div>
{/if}

<!-- ================= Toasts ================= -->
{#if visibleNotifications.length > 0}
  <div class="toasts" aria-live="polite">
    {#each visibleNotifications as n (n.id)}
      <div class="toast {n.tone}" role="status">
        <span>{n.message}</span>
        <button aria-label={tr('dismiss')} onclick={() => dismissNotification(n.id)}>✕</button>
      </div>
    {/each}
  </div>
{/if}
