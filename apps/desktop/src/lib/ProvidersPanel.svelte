<script lang="ts">
  import type { HiveBridge, ProviderCatalogEntryUi, ProviderModeUi } from './types';
  import { isTauriRuntime } from './bridge';
  import ModelPool from './ModelPool.svelte';

  export let providers: ProviderCatalogEntryUi[] = [];
  export let bridge: HiveBridge;
  export let tr: (key: string, params?: Record<string, string | number>) => string;
  export let allowPaidApi = false;

  let secretModeKey: string | null = null;
  let secretValue = '';
  let errorMessage = '';
  let busyKey: string | null = null;
  let copiedKey: string | null = null;

  function modeKey(provider: ProviderCatalogEntryUi, mode: ProviderModeUi): string {
    return `${provider.id}:${mode.id}`;
  }

  function needsSecret(mode: ProviderModeUi): boolean {
    return mode.transport.toLowerCase().includes('api') || Boolean(mode.credentialKey);
  }

  function errorText(e: unknown): string {
    return e instanceof Error ? e.message : String(e);
  }

  async function refresh() {
    errorMessage = '';
    try {
      await bridge.refreshProviders?.();
    } catch (e) {
      errorMessage = errorText(e);
    }
  }

  async function connect(provider: ProviderCatalogEntryUi, mode: ProviderModeUi, secret?: string) {
    errorMessage = '';
    busyKey = modeKey(provider, mode);
    try {
      await bridge.connectProvider?.(provider.id, mode.id, secret);
      if (secretModeKey === modeKey(provider, mode)) {
        secretModeKey = null;
        secretValue = '';
      }
    } catch (e) {
      errorMessage = errorText(e);
    } finally {
      busyKey = null;
    }
  }

  async function disconnect(provider: ProviderCatalogEntryUi, mode: ProviderModeUi) {
    errorMessage = '';
    busyKey = modeKey(provider, mode);
    try {
      await bridge.disconnectProvider?.(provider.id, mode.id);
    } catch (e) {
      errorMessage = errorText(e);
    } finally {
      busyKey = null;
    }
  }

  function startKey(provider: ProviderCatalogEntryUi, mode: ProviderModeUi) {
    secretModeKey = modeKey(provider, mode);
    secretValue = '';
    errorMessage = '';
  }

  function cancelKey() {
    secretModeKey = null;
    secretValue = '';
  }

  async function copy(text: string, key: string) {
    try {
      await navigator.clipboard?.writeText(text);
    } catch {
      /* clipboard may be unavailable */
    }
    copiedKey = key;
    setTimeout(() => {
      if (copiedKey === key) copiedKey = null;
    }, 1800);
  }

  function copyCommand(text: string | null | undefined, key: string) {
    if (!text) return;
    void copy(text, key);
  }

  function openUrl(url: string | null | undefined) {
    if (!url) return;
    void bridge.openUrl?.(url);
  }
</script>

<section class="setting-block" id="settings-providers" aria-label={tr('settingsProviders')}>
  <div class="provider-head">
    <h3>⇄ {tr('settingsProviders')}</h3>
    <button class="btn small" onclick={refresh}>{tr('providersRefresh')}</button>
  </div>
  {#if allowPaidApi}
    <div class="info-banner">{tr('providerPaidNote')}</div>
  {/if}
  {#if errorMessage}
    <div class="agent-error" role="alert"><span aria-hidden="true">✕</span> {errorMessage}</div>
  {/if}
  {#if providers.length === 0}
    <p class="muted">{tr('providersEmpty')}</p>
    <div class="info-banner">{isTauriRuntime() ? tr('providersLoadHint') : tr('providersBrowserHint')}</div>
  {:else}
    {#each providers as provider (provider.id)}
      <article class="provider-card" aria-label={provider.name}>
        <div class="provider-head">
          <strong>{provider.name}</strong>
          <span class="pill">{provider.category}</span>
          <span class="pill {provider.installed ? 'ok' : 'warn'}">{provider.installed ? tr('providerInstalled') : tr('providerNotInstalled')}</span>
          <span class="pill {provider.connected ? 'ok' : ''}">{provider.connected ? tr('providerConnected') : tr('providerNotConnected')}</span>
        </div>
        <p class="muted provider-desc">{provider.description}</p>
        {#each provider.modes as mode (mode.id)}
          {@const key = modeKey(provider, mode)}
          <div class="provider-mode">
            <div class="provider-head">
              <strong>{mode.label}</strong>
              <span class="pill mono">{mode.transport}</span>
              <span class="pill {mode.installed ? 'ok' : 'warn'}">{mode.installed ? tr('providerInstalled') : tr('providerNotInstalled')}</span>
              <span class="pill {mode.connected ? 'ok' : ''}">{mode.connected ? tr('providerConnected') : tr('providerNotConnected')}</span>
              {#if mode.authenticated === true}
                <span class="pill ok">{tr('providerAuthenticated')}</span>
              {:else if mode.authenticated === false}
                <span class="pill warn">{tr('providerNotAuthenticated')}</span>
              {:else}
                <span class="pill">{tr('providerAuthUnknown')}</span>
              {/if}
              {#if mode.credentialKey}
                <span class="pill {mode.connected ? 'ok' : 'warn'}">{mode.connected ? tr('providerApiKeySet') : tr('providerApiKeyNotSet')}</span>
              {/if}
            </div>
            {#if mode.baseUrl}
              <div class="thread-meta mono">{tr('providerBaseUrl')}: {mode.baseUrl}</div>
            {/if}
            {#if mode.notes}
              <div class="thread-meta">{tr('providerNotes')}: {mode.notes}</div>
            {/if}
            {#if mode.loginCommand}
              <div class="rule-item mono">
                {tr('providerLoginCommand')}: {mode.loginCommand}
                <button class="btn ghost small" onclick={() => copyCommand(mode.loginCommand, `${key}:login`)}>{copiedKey === `${key}:login` ? tr('providerCopied') : tr('providerCopy')}</button>
              </div>
            {/if}
            {#if mode.installCommand}
              <div class="rule-item mono">
                {tr('providerInstallCommand')}: {mode.installCommand}
                <button class="btn ghost small" onclick={() => copyCommand(mode.installCommand, `${key}:install`)}>{copiedKey === `${key}:install` ? tr('providerCopied') : tr('providerCopy')}</button>
              </div>
            {/if}
            {#if mode.connectable}
              <div class="view-actions">
                {#if needsSecret(mode)}
                  {#if mode.connected}
                    <button class="btn small danger" disabled={busyKey === key} onclick={() => disconnect(provider, mode)}>{tr('providerDisconnect')}</button>
                  {:else if secretModeKey === key}
                    <input
                      class="input"
                      type="password"
                      autocomplete="off"
                      aria-label={`${tr('providerApiKey')} ${provider.name} ${mode.label}`}
                      bind:value={secretValue}
                    />
                    <button class="btn small primary" disabled={busyKey === key || !secretValue.trim()} onclick={() => connect(provider, mode, secretValue)}>{tr('providerSaveKey')}</button>
                    <button class="btn small" onclick={cancelKey}>{tr('providerCancel')}</button>
                  {:else}
                    <button class="btn small" onclick={() => startKey(provider, mode)}>{tr('providerAddKey')}</button>
                  {/if}
                {:else if !mode.connected}
                  <button class="btn small" disabled={busyKey === key} onclick={() => connect(provider, mode)}>{tr('providerConnect')}</button>
                {/if}
              </div>
            {:else}
              <div class="provider-guided">
                <span class="pill">{tr('providerGuided')}</span>
              </div>
            {/if}
            {#if mode.execution}
              <ModelPool {bridge} {tr} providerId={mode.providerId} modeId={mode.id} modeLabel={mode.label} />
            {/if}
          </div>
        {/each}
        {#if provider.docsUrl}
          <button class="btn small ghost" onclick={() => openUrl(provider.docsUrl)}>{tr('providerOpenDocs')}</button>
        {/if}
      </article>
    {/each}
  {/if}
</section>
