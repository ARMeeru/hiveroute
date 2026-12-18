<script lang="ts">
  import type { HiveBridge, UpdateCheckUi } from './types';

  export let bridge: HiveBridge;
  export let tr: (key: string, params?: Record<string, string | number>) => string;
  export let update: UpdateCheckUi | null = null;
  export let currentVersion = '';

  let busy: 'check' | 'install' | 'suggest' | null = null;
  let errorMessage = '';

  $: version = currentVersion || update?.current || '';

  async function run(kind: 'check' | 'install' | 'suggest') {
    busy = kind;
    errorMessage = '';
    try {
      if (kind === 'check') await bridge.checkUpdate?.();
      else if (kind === 'install') await bridge.installUpdate?.();
      else await bridge.openSuggestion?.();
    } catch (e) {
      errorMessage = e instanceof Error ? e.message : String(e);
    } finally {
      busy = null;
    }
  }

  function openRelease() {
    if (update?.releaseUrl) void bridge.openUrl?.(update.releaseUrl);
  }
</script>

<section class="setting-block" aria-label={tr('updatesTitle')}>
  <h3>⇧ {tr('updatesTitle')}</h3>
  <div class="kv"><span>{tr('updatesCurrent')}</span><strong class="mono">{version || '—'}</strong></div>
  <div class="view-actions">
    <button class="btn small" disabled={busy !== null} onclick={() => run('check')}>{busy === 'check' ? tr('updatesChecking') : tr('updatesCheck')}</button>
    {#if update?.updateAvailable}
      <button class="btn small primary" disabled={busy !== null} onclick={() => run('install')}>{busy === 'install' ? tr('updatesInstalling') : tr('updatesInstall')}</button>
    {/if}
    <button class="btn small" disabled={busy !== null} onclick={() => run('suggest')}>{tr('updatesSuggest')}</button>
  </div>
  {#if errorMessage}
    <div class="agent-error" role="alert"><span aria-hidden="true">✕</span> {errorMessage}</div>
  {/if}
  {#if !update}
    <p class="muted">{tr('updatesNotChecked')}</p>
  {:else}
    <div class="panel-card" style="margin-top:8px">
      {#if update.error}
        <div class="agent-error" role="alert"><span aria-hidden="true">✕</span> {tr('updatesError')}: {update.error}</div>
      {:else if update.updateAvailable}
        <div class="kv"><span>{tr('updatesAvailable', { version: update.latest ?? '' })}</span><span class="pill accent">{update.latest}</span></div>
      {:else}
        <div class="kv"><span>{tr('updatesUpToDate')}</span><span class="pill ok">{update.current}</span></div>
      {/if}
      {#if update.notes}
        <div class="thread-meta">{tr('updatesReleaseNotes')}</div>
        <pre class="rule-item" style="white-space:pre-wrap">{update.notes}</pre>
      {/if}
      <div class="chips">
        {#if update.checkedAt}<span class="chip">{tr('updatesCheckedAt', { time: new Date(update.checkedAt).toLocaleString() })}</span>{/if}
        {#if update.releaseName}<span class="chip">{update.releaseName}</span>{/if}
        {#if update.releaseUrl}<button class="btn small ghost" onclick={openRelease}>{tr('updatesOpenRelease')}</button>{/if}
      </div>
    </div>
  {/if}
</section>
