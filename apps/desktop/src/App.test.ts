import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { render, screen, fireEvent, waitFor, within } from '@testing-library/svelte';
import App from './App.svelte';
import { MockBridge, setBridgeForTests } from './lib/bridge';
import { createDemoSnapshot } from './test/fixtures';
import { createInitialSnapshot } from './lib/mockData';

const ALLOW = /^Allow( \(A\))?$/;
const DENY = /^Deny( \(D\))?$/;

beforeEach(() => {
  setBridgeForTests(new MockBridge(createDemoSnapshot()));
});

afterEach(() => {
  setBridgeForTests(null);
});

async function renderApp() {
  const utils = render(App);
  await waitFor(() => expect(screen.getByRole('heading', { name: 'Swarm Board' })).toBeInTheDocument());
  return utils;
}

function inspector(): HTMLElement {
  return document.querySelector('.rightbar') as HTMLElement;
}

class UpdateBridge extends MockBridge {
  installed = false;

  constructor() {
    super(createDemoSnapshot());
    this.snapshot.update = {
      current: '0.1.0',
      latest: '0.2.0',
      updateAvailable: true,
      releaseUrl: 'https://github.com/example/hiveroute/releases/tag/v0.2.0',
      releaseName: 'v0.2.0',
      publishedAt: null,
      notes: 'Bug fixes',
      assetName: null,
      assetUrl: null,
      checksumUrl: null,
      checkedAt: new Date().toISOString(),
      error: null,
    };
  }

  override async installUpdate(): Promise<void> {
    this.installed = true;
    await super.installUpdate();
  }
}

describe('App workspace', () => {
  it('renders the swarm board, limits, router preview, task cards and approvals', async () => {
    await renderApp();
    expect(screen.getAllByText('Implement CSV export endpoint').length).toBeGreaterThan(0);
    expect(screen.getByTestId('router-preview').textContent).toContain('medium');
    expect(screen.getByTestId('router-preview').textContent).toContain('weekly 61%');
    expect(screen.getAllByText(/78% remaining/).length).toBeGreaterThan(0);
    expect(screen.getAllByText(/61% remaining/).length).toBeGreaterThan(0);
    expect(screen.getAllByText(/Run command: git push origin main/).length).toBeGreaterThan(0);
    expect(screen.getAllByRole('button', { name: ALLOW }).length).toBeGreaterThan(1);
    expect(screen.getByText(/38 MB core/)).toBeInTheDocument();
    expect(screen.getAllByText(/Codex 0\.174\.0/).length).toBeGreaterThan(0);
  });

  it('switches board views between cards, DAG, list and timeline', async () => {
    await renderApp();
    await fireEvent.click(screen.getByRole('button', { name: 'DAG' }));
    expect(screen.getByLabelText('DAG view')).toBeInTheDocument();
    expect(screen.getAllByText(/Level 0/).length).toBe(1);
    await fireEvent.click(screen.getByRole('button', { name: 'List' }));
    expect(screen.getByRole('table')).toBeInTheDocument();
    expect(screen.getAllByText('codex/runtime-deep · medium').length).toBeGreaterThan(0);
    await fireEvent.click(screen.getByRole('button', { name: 'Timeline' }));
    expect(screen.getByLabelText('Timeline view')).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Cards' }));
    expect(screen.getByText('Explore project context')).toBeInTheDocument();
  });

  it('submits a new task from the composer and updates the router preview', async () => {
    await renderApp();
    const input = screen.getByLabelText(/Describe a task/) as HTMLTextAreaElement;
    await fireEvent.input(input, { target: { value: 'Write a Blender bpy script for cubes' } });
    expect(screen.getByTestId('router-preview').textContent).toContain('high');
    await fireEvent.click(screen.getByRole('button', { name: 'Run' }));
    await waitFor(() => expect(screen.getAllByText(/Write a Blender bpy script for cubes/).length).toBeGreaterThan(1));
    expect((screen.getByLabelText(/Describe a task/) as HTMLTextAreaElement).value).toBe('');
    expect(screen.getByText(/New task queued/)).toBeInTheDocument();
  });

  it('opens the plan & cost preview and confirms the swarm plan', async () => {
    await renderApp();
    const input = screen.getByLabelText(/Describe a task/) as HTMLTextAreaElement;
    await fireEvent.input(input, { target: { value: 'Add CSV export with tests' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Preview plan & cost' }));
    const dialog = await screen.findByRole('dialog', { name: /Plan & cost preview/i });
    expect(within(dialog).getByText('Implement the change')).toBeInTheDocument();
    expect(within(dialog).getByText('Update documentation')).toBeInTheDocument();
    expect(within(dialog).getByText(/Paid API fallbacks are disabled/)).toBeInTheDocument();
    await fireEvent.click(within(dialog).getByRole('button', { name: 'Confirm & run' }));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: /Plan & cost preview/i })).not.toBeInTheDocument());
    await waitFor(() => expect(screen.getAllByText(/Swarm plan confirmed/).length).toBeGreaterThan(0));
    expect(screen.getAllByText('Explore project context').length).toBeGreaterThanOrEqual(2);
  });

  it('allows and denies approvals in the inspector and expands Why traces', async () => {
    await renderApp();
    const insp = inspector();
    expect(within(insp).getAllByRole('button', { name: ALLOW }).length).toBe(2);
    await fireEvent.click(within(insp).getAllByRole('button', { name: ALLOW })[0]);
    await waitFor(() => expect(within(insp).getAllByRole('button', { name: ALLOW }).length).toBe(1));
    expect(screen.getAllByText(/Approval granted/).length).toBeGreaterThan(0);
    await fireEvent.click(within(insp).getByRole('button', { name: DENY }));
    await waitFor(() => expect(within(insp).queryAllByRole('button', { name: ALLOW }).length).toBe(0));
    expect(screen.getByText(/No pending approvals\./)).toBeInTheDocument();
    expect(screen.getAllByText(/Approval denied/).length).toBeGreaterThan(0);

    const whyButtons = screen.getAllByRole('button', { name: 'Why?' });
    await fireEvent.click(whyButtons[0]);
    expect(screen.getAllByText(/required_tier:/).length).toBeGreaterThan(0);
    expect(screen.getByRole('button', { name: /Structured trace/ })).toBeInTheDocument();
  });

  it('pauses, resumes and rolls back tasks from the board', async () => {
    await renderApp();
    const cards = document.querySelectorAll('.agent-card');
    const implCard = Array.from(cards).find((c) => c.textContent?.includes('Implement CSV export endpoint')) as HTMLElement;
    await fireEvent.click(within(implCard).getByRole('button', { name: 'Pause' }));
    await waitFor(() => expect(within(implCard).getByRole('button', { name: 'Resume' })).toBeInTheDocument());
    await fireEvent.click(within(implCard).getByRole('button', { name: 'Resume' }));
    await waitFor(() => expect(within(implCard).getByRole('button', { name: 'Pause' })).toBeInTheDocument());
    await fireEvent.click(within(implCard).getByRole('button', { name: 'Rollback task' }));
    await waitFor(() => expect(within(implCard).getByText(/Rolled back/)).toBeInTheDocument());
    expect(screen.getAllByText(/Task rolled back to its snapshot/).length).toBeGreaterThan(0);
  });
});

describe('App navigation, stats, decisions, diagnostics, settings', () => {
  it('navigates to Statistics and exports', async () => {
    await renderApp();
    await fireEvent.click(screen.getByRole('button', { name: 'Statistics' }));
    expect(screen.getByRole('heading', { name: 'Statistics' })).toBeInTheDocument();
    expect(screen.getByText(/Savings vs always-high/)).toBeInTheDocument();
    expect(screen.getByText(/measured on 169 of 180 turns/)).toBeInTheDocument();
    expect(screen.getByText('Methodology:')).toBeInTheDocument();
    const filter = screen.getByLabelText('Filter by model') as HTMLSelectElement;
    await fireEvent.change(filter, { target: { value: 'runtime-deep' } });
    expect(screen.getAllByText('runtime-deep').length).toBeGreaterThan(0);
    await fireEvent.click(screen.getByRole('button', { name: 'Export JSON' }));
    expect(screen.getByText('Exported hiveroute-stats.json')).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Export CSV' }));
    expect(screen.getByText('Exported hiveroute-stats.csv')).toBeInTheDocument();
  });

  it('filters erroneous router decisions, expands traces and flags decisions as wrong', async () => {
    await renderApp();
    await fireEvent.click(screen.getByRole('button', { name: 'Router decisions' }));
    expect(screen.getByRole('heading', { name: 'Router decisions' })).toBeInTheDocument();
    expect(screen.getAllByText('Audit authentication flow').length).toBeGreaterThan(0);
    await fireEvent.click(screen.getByLabelText(/Erroneous decisions only/));
    expect(screen.queryByText('Implement CSV export endpoint')).not.toBeInTheDocument();
    expect(screen.getAllByText('Audit authentication flow').length).toBeGreaterThan(0);
    expect(screen.getByText(/Wrong decision/)).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Why?' }));
    expect(screen.getByText('Structured trace')).toBeInTheDocument();
    expect(screen.getByText('Rules fired')).toBeInTheDocument();
    expect(screen.getByText('Candidate scores')).toBeInTheDocument();
    expect(screen.getByText(/fallback_chain:/)).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: /Flagged as wrong/ }));
    await waitFor(() => expect(screen.getByText(/No router decisions match this filter/)).toBeInTheDocument());
  });

  it('runs diagnostics, copies report and shows versions/paths/health', async () => {
    await renderApp();
    await fireEvent.click(screen.getByRole('button', { name: 'Diagnostics' }));
    expect(screen.getByRole('heading', { name: 'Diagnostics' })).toBeInTheDocument();
    expect(screen.getAllByText('codex_binary').length).toBeGreaterThan(0);
    expect(screen.getByText(/1\.8 ms/)).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Run checks' }));
    await waitFor(() => expect(screen.getAllByText(/Doctor checks completed/).length).toBeGreaterThan(0));
    await fireEvent.click(screen.getByRole('button', { name: 'Copy report (no secrets)' }));
    await waitFor(() => expect(screen.getByRole('button', { name: /Copied/ })).toBeInTheDocument());
  });

  it('edits settings, theme and language, and saves through the bridge', async () => {
    await renderApp();
    await fireEvent.click(screen.getByRole('button', { name: 'Language' }));
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Роевая доска' })).toBeInTheDocument());
    await fireEvent.click(screen.getByRole('button', { name: 'Язык' }));
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Swarm Board' })).toBeInTheDocument());

    await fireEvent.click(screen.getByRole('button', { name: 'Theme' }));
    expect(document.documentElement.getAttribute('data-theme')).toBe('light');

    await fireEvent.click(within(screen.getByRole('navigation', { name: 'Primary navigation' })).getByRole('button', { name: 'Settings' }));
    expect(screen.getByRole('heading', { name: 'Settings' })).toBeInTheDocument();
    expect(screen.getAllByText(/Providers/).length).toBeGreaterThan(0);
    const reserve = screen.getByLabelText('Reserve %') as HTMLInputElement;
    await fireEvent.input(reserve, { target: { value: '20' } });
    const blockSecrets = screen.getByLabelText('Block prompts containing secrets') as HTMLInputElement;
    expect(blockSecrets.checked).toBe(true);
    await fireEvent.click(blockSecrets);
    expect(blockSecrets.checked).toBe(false);
    await fireEvent.click(screen.getByLabelText('Local model'));
    await fireEvent.click(screen.getByLabelText('Enable github'));
    const selects = screen.getAllByRole('combobox') as HTMLSelectElement[];
    const langSelect = selects.find((el) => el.value === 'en')!;
    await fireEvent.change(langSelect, { target: { value: 'ru' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Save settings' }));
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Роевая доска' })).toBeInTheDocument());
    expect(screen.getAllByText(/Settings saved locally and audited/).length).toBeGreaterThan(0);
    await fireEvent.click(screen.getByRole('button', { name: 'Язык' }));
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Swarm Board' })).toBeInTheDocument());
  });
});

describe('App onboarding, palette, shortcuts, empty and error states', () => {
  it('walks the 5-step onboarding wizard with real snapshot data', async () => {
    await renderApp();
    await fireEvent.click(screen.getByRole('button', { name: 'Setup wizard' }));
    expect(screen.getByRole('heading', { name: 'Welcome to HiveRoute' })).toBeInTheDocument();
    expect(screen.getByText(/Step 1 of 5/)).toBeInTheDocument();
    expect(screen.getByText('codex_binary')).toBeInTheDocument();
    expect(screen.getByText(/codex-cli 0\.174\.0/)).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: /^Next/ }));
    expect(screen.getByText(/Step 2 of 5/)).toBeInTheDocument();
    expect(screen.getByText(/logged in \(chatgpt, plan=plus\)/)).toBeInTheDocument();
    expect(screen.queryByLabelText('Simulate Codex signed-out error state')).not.toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: /^Next/ }));
    expect(screen.getByText(/Step 3 of 5/)).toBeInTheDocument();
    expect(screen.getByText(/Codex · agent/)).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: /^Next/ }));
    expect(screen.getByText(/Step 4 of 5/)).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: /^Next/ }));
    expect(screen.getByText(/Step 5 of 5/)).toBeInTheDocument();
    expect(screen.getByText('workspace-write')).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Finish setup' }));
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Swarm Board' })).toBeInTheDocument());
  });

  it('opens command palette with Ctrl+K, runs commands and filters items', async () => {
    await renderApp();
    await fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    const palette = screen.getByRole('dialog', { name: 'Command palette' });
    expect(within(palette).getByText('Open statistics')).toBeInTheDocument();
    const paletteInput = within(palette).getByPlaceholderText('Type a command or search…');
    await fireEvent.input(paletteInput, { target: { value: 'diagnostics' } });
    await fireEvent.click(within(palette).getByRole('button', { name: /Open diagnostics/ }));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Command palette' })).not.toBeInTheDocument());
    expect(screen.getByRole('heading', { name: 'Diagnostics' })).toBeInTheDocument();
  });

  it('shows keyboard shortcuts with ? and closes with Escape', async () => {
    await renderApp();
    await fireEvent.keyDown(window, { key: '?' });
    expect(screen.getByRole('dialog', { name: 'Keyboard shortcuts' })).toBeInTheDocument();
    expect(screen.getByText(/Ctrl\/Cmd\+K — command palette/)).toBeInTheDocument();
    await fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Keyboard shortcuts' })).not.toBeInTheDocument());
  });

  it('shows the empty board state and starts from an example', async () => {
    setBridgeForTests(new MockBridge(createInitialSnapshot()));
    await renderApp();
    expect(screen.getByRole('heading', { name: 'No tasks on the board yet' })).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Fix failing parser test in CSV export' }));
    expect((screen.getByLabelText(/Describe a task/) as HTMLTextAreaElement).value).toContain('Fix failing parser test');
    await fireEvent.click(screen.getByRole('button', { name: 'Run' }));
    await waitFor(() => expect(screen.getAllByText(/Fix failing parser test in CSV export/).length).toBeGreaterThan(0));
    expect(screen.queryByRole('heading', { name: 'No tasks on the board yet' })).not.toBeInTheDocument();
  });

  it('supports A/D keyboard decisions on the focused approval queue', async () => {
    await renderApp();
    const insp = inspector();
    expect(within(insp).getAllByRole('button', { name: ALLOW }).length).toBe(2);
    await fireEvent.keyDown(document.body, { key: 'a' });
    await waitFor(() => expect(within(insp).getAllByRole('button', { name: ALLOW }).length).toBe(1));
    await fireEvent.keyDown(document.body, { key: 'd' });
    await waitFor(() => expect(within(insp).queryAllByRole('button', { name: ALLOW }).length).toBe(0));
  });
});

describe('Providers and updates', () => {
  async function openSettings() {
    await renderApp();
    await fireEvent.click(within(screen.getByRole('navigation', { name: 'Primary navigation' })).getByRole('button', { name: 'Settings' }));
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Settings' })).toBeInTheDocument());
  }

  it('opens the dedicated Providers view and shows OpenCode CLI/API instructions', async () => {
    await renderApp();
    const nav = screen.getByRole('navigation', { name: 'Primary navigation' });
    await fireEvent.click(within(nav).getByRole('button', { name: 'Providers' }));
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Providers' })).toBeInTheDocument());
    const card = screen.getByRole('article', { name: 'OpenCode' });
    expect(within(card).getByText('OpenCode CLI')).toBeInTheDocument();
    expect(within(card).getByText('OpenCode inference API')).toBeInTheDocument();
    expect(within(card).getByText(/opencode auth login/)).toBeInTheDocument();
    expect(within(card).getByText(/provider\.opencode\.api_key|OpenCode Zen\/Console/)).toBeInTheDocument();
    expect(within(card).getByRole('button', { name: 'Open docs' })).toBeInTheDocument();
  });

  it('explains how to load the catalog when the browser preview has no hive core', async () => {
    setBridgeForTests(new MockBridge());
    await renderApp();
    const nav = screen.getByRole('navigation', { name: 'Primary navigation' });
    await fireEvent.click(within(nav).getByRole('button', { name: 'Providers' }));
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Providers' })).toBeInTheDocument());
    expect(screen.getByText(/Browser preview cannot run the local hive core/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Refresh providers' })).toBeInTheDocument();
  });

  it('lists the provider catalog and connects / disconnects an API key', async () => {
    await openSettings();
    expect(screen.getByText('OpenAI-compatible API')).toBeInTheDocument();
    let card = screen.getByRole('article', { name: 'OpenAI-compatible API' });
    expect(within(card).getByText('API key not set')).toBeInTheDocument();
    await fireEvent.click(within(card).getByRole('button', { name: 'Add API key' }));
    const input = within(card).getByLabelText(/API key OpenAI-compatible API/);
    await fireEvent.input(input, { target: { value: 'sk-test-123' } });
    await fireEvent.click(within(card).getByRole('button', { name: 'Save key' }));
    await waitFor(() => expect(within(card).getByText('API key saved')).toBeInTheDocument());
    card = screen.getByRole('article', { name: 'OpenAI-compatible API' });
    await fireEvent.click(within(card).getByRole('button', { name: 'Disconnect' }));
    await waitFor(() => expect(within(card).getByText('API key not set')).toBeInTheDocument());
  });

  it('checks updates and triggers the GitHub feature request action', async () => {
    await openSettings();
    expect(screen.getByText('Not checked yet.')).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Check for updates' }));
    await waitFor(() => expect(screen.getAllByText(/GitHub update check requires the desktop app/).length).toBeGreaterThan(0));
    await fireEvent.click(screen.getByRole('button', { name: 'Suggest a feature' }));
    await waitFor(() => expect(screen.getAllByText(/GitHub feature requests require the desktop app/).length).toBeGreaterThan(0));
  });

  it('installs an available update', async () => {
    const updateBridge = new UpdateBridge();
    setBridgeForTests(updateBridge);
    await openSettings();
    expect(screen.getByText(/Update available: 0\.2\.0/)).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Install update' }));
    await waitFor(() => expect(updateBridge.installed).toBe(true));
  });
});
