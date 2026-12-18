<script lang="ts">
  import type { HiveBridge, ProviderModelUi } from './types';

  export let bridge: HiveBridge;
  export let tr: (key: string, params?: Record<string, string | number>) => string;
  export let providerId: string;
  export let modeId = '';
  export let modeLabel = '';

  let loading = false;
  let loaded = false;
  let models: ProviderModelUi[] = [];
  let loadError = '';
  let pendingId: string | null = null;
  let bulkBusy = false;
  let rowErrors: Record<string, string> = {};
  let filterQuery = '';

  $: enabledCount = models.filter((m) => m.enabled).length;
  $: visibleModels = models.filter((m) => {
    const q = filterQuery.trim().toLowerCase();
    return !q || m.id.toLowerCase().includes(q) || m.displayName.toLowerCase().includes(q);
  });

  const COST_KEYS: Record<string, string> = {
    free: 'modelPoolCostFree',
    subscription: 'modelPoolCostSubscription',
    metered: 'modelPoolCostMetered',
  };

  function errorText(e: unknown): string {
    return e instanceof Error ? e.message : String(e);
  }

  function costLabel(costClass: string): string {
    const key = COST_KEYS[costClass];
    return key ? tr(key) : costClass;
  }

  function formatContext(tokens: number): string {
    if (!Number.isFinite(tokens) || tokens <= 0) return '—';
    return tokens >= 1000 ? `${Math.round(tokens / 1000)}k` : String(tokens);
  }

  async function load() {
    if (loading) return;
    const list = bridge.listProviderModels;
    loadError = '';
    rowErrors = {};
    if (!list) {
      loadError = tr('modelPoolUnavailable');
      return;
    }
    loading = true;
    try {
      const result = await list.call(bridge, providerId);
      if (result.error) {
        loadError = result.error;
      } else {
        models = result.models.map((m) => ({ ...m }));
        loaded = true;
      }
    } catch (e) {
      loadError = errorText(e);
    } finally {
      loading = false;
    }
  }

  async function toggle(model: ProviderModelUi, input: HTMLInputElement) {
    if (pendingId !== null || bulkBusy) {
      input.checked = model.enabled;
      return;
    }
    const setEnabled = bridge.setModelEnabled;
    if (!setEnabled) {
      input.checked = model.enabled;
      rowErrors = { ...rowErrors, [model.id]: tr('modelPoolUnavailable') };
      return;
    }
    pendingId = model.id;
    rowErrors = { ...rowErrors, [model.id]: '' };
    try {
      const result = await setEnabled.call(bridge, providerId, model.id, !model.enabled);
      models = models.map((m) => (m.id === model.id ? { ...m, enabled: result.enabled } : m));
    } catch (e) {
      input.checked = model.enabled;
      rowErrors = { ...rowErrors, [model.id]: errorText(e) };
    } finally {
      pendingId = null;
    }
  }

  async function setAll(enabled: boolean) {
    if (bulkBusy || pendingId !== null) return;
    const setEnabled = bridge.setModelEnabled;
    if (!setEnabled) {
      loadError = tr('modelPoolUnavailable');
      return;
    }
    bulkBusy = true;
    try {
      for (const model of models.filter((m) => m.enabled !== enabled)) {
        try {
          const result = await setEnabled.call(bridge, providerId, model.id, enabled);
          models = models.map((m) => (m.id === model.id ? { ...m, enabled: result.enabled } : m));
        } catch (e) {
          rowErrors = { ...rowErrors, [model.id]: errorText(e) };
        }
      }
    } finally {
      bulkBusy = false;
    }
  }
</script>

<section
  class="model-pool"
  aria-label={modeLabel ? `${tr('modelPoolTitle')} · ${modeLabel}` : tr('modelPoolTitle')}
  data-testid={`model-pool-${providerId}-${modeId}`}
>
  <div class="model-pool-head">
    <strong>{tr('modelPoolTitle')}</strong>
    <button class="btn small" disabled={loading} aria-busy={loading} onclick={load}>
      {loading ? tr('modelPoolLoading') : loaded ? tr('modelPoolRefresh') : tr('modelPoolCheck')}
    </button>
  </div>
  {#if loadError}
    <div class="agent-error" role="alert">
      <span aria-hidden="true">✕</span>
      {loadError}
      <button class="btn small" onclick={load}>{tr('modelPoolRetry')}</button>
    </div>
  {/if}
  {#if loading && !loaded}
    <p class="muted" role="status">{tr('modelPoolLoading')}</p>
  {/if}
  {#if loaded}
    {#if models.length === 0}
      <p class="muted">{tr('modelPoolEmpty')}</p>
    {:else}
      <div class="chips">
        <span class="pill" data-testid="model-pool-count">{tr('modelPoolCount', { enabled: enabledCount, total: models.length })}</span>
      </div>
      {#if models.length > 1}
        <div class="view-actions">
          <button class="btn small" disabled={bulkBusy || pendingId !== null} onclick={() => setAll(true)}>{tr('modelPoolEnableAll')}</button>
          <button class="btn small" disabled={bulkBusy || pendingId !== null} onclick={() => setAll(false)}>{tr('modelPoolDisableAll')}</button>
        </div>
      {/if}
      {#if models.length > 8}
        <input
          class="input"
          type="search"
          placeholder={tr('modelPoolFilter')}
          aria-label={tr('modelPoolFilter')}
          bind:value={filterQuery}
        />
      {/if}
      <div class="model-list">
        {#each visibleModels as model (model.id)}
          <div class="model-row" data-model-id={model.id}>
            <div class="model-row-main">
              <strong>{model.displayName}</strong>
              <span class="mono thread-meta">{model.id}</span>
            </div>
            <div class="chips">
              <span class="pill">{tr('modelPoolDefaultEffort', { effort: model.defaultEffort })}</span>
              <span class="pill">{tr('modelPoolContext', { ctx: formatContext(model.contextWindow) })}</span>
              {#if model.supportsTools}<span class="pill">{tr('modelPoolTools')}</span>{/if}
              {#if model.supportsVision}<span class="pill">{tr('modelPoolVision')}</span>{/if}
              <span class="pill">{costLabel(model.costClass)}</span>
            </div>
            <label class="check-row model-toggle">
              <input
                type="checkbox"
                checked={model.enabled}
                disabled={pendingId === model.id || bulkBusy}
                aria-label={`${tr('modelPoolEnabled')}: ${model.displayName} (${model.id})`}
                onchange={(e) => toggle(model, e.currentTarget)}
              />
              {tr('modelPoolEnabled')}
            </label>
            {#if rowErrors[model.id]}
              <div class="agent-error" role="alert"><span aria-hidden="true">✕</span> {rowErrors[model.id]}</div>
            {/if}
          </div>
        {/each}
      </div>
    {/if}
  {/if}
</section>

<style>
  .model-pool {
    margin-top: 8px;
    padding: 8px;
    border: 1px solid var(--line-2);
    border-radius: 7px;
    background: color-mix(in srgb, var(--bg-2) 55%, transparent);
  }
  .model-pool-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 6px;
  }
  .model-list {
    display: grid;
    gap: 6px;
  }
  .model-row {
    display: grid;
    gap: 4px;
    padding: 7px;
    border: 1px solid var(--line-2);
    border-radius: 6px;
    background: var(--bg-1);
  }
  .model-row-main {
    display: flex;
    align-items: baseline;
    gap: 8px;
    flex-wrap: wrap;
  }
  .model-toggle {
    margin: 0;
  }
</style>
