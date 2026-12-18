import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { render, screen, fireEvent, waitFor, within } from '@testing-library/svelte';
import axe from 'axe-core';
import App from './App.svelte';
import { MockBridge, setBridgeForTests } from './lib/bridge';
import { createDemoSnapshot } from './test/fixtures';

beforeEach(() => {
  setBridgeForTests(new MockBridge(createDemoSnapshot()));
});

afterEach(() => {
  setBridgeForTests(null);
});

async function runAxe() {
  const results = await axe.run(document.body, {
    rules: {
      // jsdom cannot compute layout/color contrast reliably; contrast is covered by tokens and mockup checks.
      'color-contrast': { enabled: false },
    },
  });
  const severe = results.violations.filter((v) => v.impact === 'serious' || v.impact === 'critical');
  return severe.map((v) => ({ id: v.id, impact: v.impact, description: v.description, nodes: v.nodes.map((n) => n.target.join(' ')).slice(0, 4) }));
}

describe('accessibility (axe)', () => {
  it('workspace has no serious or critical axe violations', async () => {
    render(App);
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Swarm Board' })).toBeInTheDocument());
    const violations = await runAxe();
    expect(violations).toEqual([]);
  });

  it('statistics, decisions, diagnostics and settings views are accessible', async () => {
    render(App);
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Swarm Board' })).toBeInTheDocument());
    for (const view of ['Statistics', 'Router decisions', 'Diagnostics', 'Providers', 'Settings']) {
      await fireEvent.click(screen.getByRole('button', { name: view }));
      await waitFor(() => expect(screen.getByRole('heading', { name: view })).toBeInTheDocument());
      const violations = await runAxe();
      expect(violations, `view ${view}`).toEqual([]);
    }
  });

  it('provider model pool has no serious axe violations once loaded', async () => {
    render(App);
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Swarm Board' })).toBeInTheDocument());
    await fireEvent.click(screen.getByRole('button', { name: 'Providers' }));
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Providers' })).toBeInTheDocument());
    const card = screen.getByRole('article', { name: 'OpenCode' });
    const mode = within(card).getByText('OpenCode CLI').closest('.provider-mode') as HTMLElement;
    await fireEvent.click(within(mode).getByRole('button', { name: 'Check model pool' }));
    await waitFor(() => expect(within(mode).getByText('opencode-fast')).toBeInTheDocument());
    expect(await runAxe()).toEqual([]);
  });

  it('onboarding, approvals tab, plan modal and command palette are accessible', async () => {
    render(App);
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Swarm Board' })).toBeInTheDocument());
    await fireEvent.click(screen.getByRole('button', { name: 'Preview plan & cost' }));
    await waitFor(() => expect(screen.getByRole('dialog', { name: /Plan & cost preview/i })).toBeInTheDocument());
    expect(await runAxe()).toEqual([]);
    await fireEvent.keyDown(window, { key: 'Escape' });
    await fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    await waitFor(() => expect(screen.getByRole('dialog', { name: 'Command palette' })).toBeInTheDocument());
    expect(await runAxe()).toEqual([]);
    await fireEvent.keyDown(window, { key: 'Escape' });
    await fireEvent.click(screen.getByRole('button', { name: 'Setup wizard' }));
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Welcome to HiveRoute' })).toBeInTheDocument());
    expect(await runAxe()).toEqual([]);
    await fireEvent.click(screen.getByRole('button', { name: /^Next/ }));
    expect(await runAxe()).toEqual([]);
  });
});
