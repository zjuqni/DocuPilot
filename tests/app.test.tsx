import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { App } from '../src/app/App';
import { useSession } from '../src/stores/session';
import type { Job, JobStatus } from '../src/types/domain';

const m = vi.hoisted(() => ({ invoke: vi.fn() }));

vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));
vi.mock('@tauri-apps/api/webview', () => ({
  getCurrentWebview: () => ({ onDragDropEvent: vi.fn().mockResolvedValue(vi.fn()) }),
}));
vi.mock('@tauri-apps/api/core', () => ({ isTauri: () => true, invoke: m.invoke }));

const settings = {
  language: 'en',
  theme: 'dark',
  outputDirectory: '',
  namingPolicy: 'number',
  concurrency: 1,
  recoveryDirectory: '',
  recoveryLimitMb: 512,
  historyRetentionDays: 30,
  temporaryRetentionDays: 7,
  adapterPaths: {},
  whisperModel: '',
  voice: '',
  ocrPackages: [],
  reducedMotion: false,
} as const;

let currentJobs: Job[] = [];

function job(id: string, state: JobStatus, rollbackAvailable = false): Job {
  return {
    id,
    kind: `job-${id}`,
    state,
    progress: 0,
    createdAt: '',
    updatedAt: '',
    rollbackAvailable,
  };
}

function listJobCalls() {
  return m.invoke.mock.calls.filter(([command]) => command === 'list_jobs').length;
}

beforeEach(() => {
  useSession.setState({
    section: 'home',
    locale: 'en',
    selectedRoot: null,
    queueOpen: false,
    sidebarCollapsed: false,
  });
  currentJobs = [];
  m.invoke.mockReset();
  m.invoke.mockImplementation((command: string) => {
    if (command === 'list_capabilities' || command === 'detect_adapters') return Promise.resolve([]);
    if (command === 'list_jobs') return Promise.resolve(currentJobs);
    if (command === 'get_settings') return Promise.resolve(settings);
    if (['cancel_job', 'retry_job', 'rollback_job'].includes(command)) return Promise.resolve();
    return Promise.resolve();
  });
});

describe('application shell', () => {
  it('navigates with accessible buttons and opens queue', async () => {
    render(<App />);
    expect(screen.getByRole('button', { name: 'Collapse sidebar' })).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Collapse sidebar' }));
    expect(screen.getByRole('button', { name: 'Expand sidebar' })).toBeInTheDocument();
    const navigation = within(screen.getByRole('navigation'));
    for (const name of ['Home', 'Convert', 'Forms', 'Clean', 'Read', 'Compare', 'History', 'Settings']) {
      expect(navigation.getByRole('button', { name })).toBeInTheDocument();
    }
    expect(await screen.findByText('What do you need to do?')).toBeInTheDocument();
    await userEvent.click(screen.getAllByRole('button', { name: 'Convert' })[0]);
    expect(await screen.findByText('Conversion routes')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Open queue' }));
    expect(screen.getByLabelText('Global queue')).toBeInTheDocument();
  });

  it('traps queue focus, closes on Escape, and restores the trigger', async () => {
    currentJobs = [job('running', 'running')];
    const user = userEvent.setup();
    render(<App />);
    const trigger = await screen.findByRole('button', { name: 'Open queue' });
    await user.click(trigger);
    const dialog = screen.getByRole('dialog', { name: 'Global queue' });
    const close = within(dialog).getByRole('button', { name: 'Close queue' });
    const surface = document.querySelector('.app-surface') as HTMLElement & { inert?: boolean };
    expect(close).toHaveFocus();
    expect(surface).toHaveAttribute('aria-hidden', 'true');
    await user.tab({ shift: true });
    expect(within(dialog).getByRole('button', { name: 'Cancel conversion' })).toHaveFocus();
    const originalFocus = trigger.focus.bind(trigger);
    const focus = vi.spyOn(trigger, 'focus').mockImplementation(() => {
      expect(surface).not.toHaveAttribute('aria-hidden');
      expect(surface.inert).not.toBe(true);
      originalFocus();
    });
    await user.keyboard('{Escape}');
    expect(screen.queryByRole('dialog', { name: 'Global queue' })).not.toBeInTheDocument();
    await waitFor(() => expect(trigger).toHaveFocus());
    focus.mockRestore();
  });

  it('loads and renders the queue when opened, then clears its poll on close', async () => {
    currentJobs = [job('running', 'running')];
    const setInterval = vi.spyOn(window, 'setInterval');
    const clearInterval = vi.spyOn(window, 'clearInterval');
    render(<App />);
    await screen.findByText('What do you need to do?');
    const initialListCalls = listJobCalls();
    await userEvent.click(screen.getByRole('button', { name: 'Open queue' }));
    const queue = await screen.findByLabelText('Global queue');
    expect(within(queue).getByText('job-running')).toBeInTheDocument();
    await waitFor(() => expect(listJobCalls()).toBeGreaterThan(initialListCalls));
    expect(setInterval).toHaveBeenCalledWith(expect.any(Function), 1500);
    await userEvent.click(within(queue).getByRole('button', { name: 'Close queue' }));
    expect(screen.queryByLabelText('Global queue')).not.toBeInTheDocument();
    expect(clearInterval).toHaveBeenCalled();
    setInterval.mockRestore();
    clearInterval.mockRestore();
  });

  it('does not overlap queue polls while a delayed response is in flight', async () => {
    render(<App />);
    await screen.findByText('What do you need to do?');
    let resolvePoll: ((jobs: Job[]) => void) | undefined;
    m.invoke.mockImplementation((command: string) => {
      if (command === 'list_jobs') return new Promise<Job[]>((resolve) => (resolvePoll = resolve));
      return Promise.resolve();
    });
    m.invoke.mockClear();

    await userEvent.click(screen.getByRole('button', { name: 'Open queue' }));
    await waitFor(() => expect(listJobCalls()).toBe(1));
    await new Promise<void>((resolve) => window.setTimeout(resolve, 1600));
    expect(listJobCalls()).toBe(1);

    resolvePoll?.([]);
    await userEvent.click(within(screen.getByLabelText('Global queue')).getByRole('button', { name: 'Close queue' }));
  });

  it('exposes queue actions only for their legal states and refreshes after each action', async () => {
    currentJobs = [
      job('queued', 'queued'),
      job('preparing', 'preparing'),
      job('running', 'running'),
      job('paused', 'paused'),
      job('failed', 'failed'),
      job('cancelled', 'cancelled'),
      job('completed-rollback', 'completed', true),
      job('completed-no-rollback', 'completed'),
      job('rolling-back', 'rolling_back'),
      job('rolled-back', 'rolled_back'),
    ];
    render(<App />);
    await screen.findByText('What do you need to do?');
    await userEvent.click(screen.getByRole('button', { name: 'Open queue' }));
    const queue = await screen.findByLabelText('Global queue');
    const row = (id: string) => within(queue).getByText(`job-${id}`).closest('li') as HTMLElement;

    expect(within(queue).getAllByRole('button', { name: 'Cancel conversion' })).toHaveLength(4);
    expect(within(queue).getAllByRole('button', { name: 'Retry' })).toHaveLength(2);
    expect(within(queue).getAllByRole('button', { name: 'Rollback' })).toHaveLength(1);
    for (const id of ['completed-no-rollback', 'rolling-back', 'rolled-back']) {
      expect(within(row(id)).queryAllByRole('button')).toHaveLength(0);
    }

    const listCallsBeforeActions = listJobCalls();
    for (const id of ['queued', 'preparing', 'running', 'paused']) {
      await userEvent.click(within(row(id)).getByRole('button', { name: 'Cancel conversion' }));
      expect(m.invoke).toHaveBeenCalledWith('cancel_job', { id });
    }
    for (const id of ['failed', 'cancelled']) {
      await userEvent.click(within(row(id)).getByRole('button', { name: 'Retry' }));
      expect(m.invoke).toHaveBeenCalledWith('retry_job', { id });
    }
    await userEvent.click(within(row('completed-rollback')).getByRole('button', { name: 'Rollback' }));
    expect(m.invoke).toHaveBeenCalledWith('rollback_job', { id: 'completed-rollback' });
    await waitFor(() => expect(listJobCalls()).toBeGreaterThan(listCallsBeforeActions));
  });
});
