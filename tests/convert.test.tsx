import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, expect, it, vi } from 'vitest';
import { ConvertWorkspace } from '../src/features/convert/ConvertWorkspace';
import { t } from '../src/i18n';
import type { Settings } from '../src/types/domain';

const m = vi.hoisted(() => ({ isTauri: vi.fn(), open: vi.fn(), invoke: vi.fn() }));

vi.mock('@tauri-apps/plugin-dialog', () => ({ open: m.open }));
vi.mock('@tauri-apps/api/core', () => ({ invoke: m.invoke, isTauri: m.isTauri }));

const asset = {
  id: '\u00f1',
  canonicalPath: 'C:/\u00e1.txt',
  name: '\u00e1.txt',
  extension: 'txt',
  detectedMime: 'text/plain',
  size: 1,
  modifiedAt: 'now',
  hash: 'hash',
  safeMetadata: {},
};
const capabilities = [
  {
    id: 'txt-to-docx',
    displayNameKey: 'cap.txtToDocx',
    category: 'document',
    inputFormats: ['txt'],
    outputFormats: ['docx'],
    adapterId: 'worker',
    fidelity: 'semantic',
    optionsSchema: {},
    requiredTools: [],
    preflightChecks: [],
    outputValidators: [],
  },
  {
    id: 'pdf-to-docx',
    displayNameKey: 'cap.pdfToDocx',
    category: 'document',
    inputFormats: ['pdf'],
    outputFormats: ['docx'],
    adapterId: 'x',
    fidelity: 'semantic',
    optionsSchema: {},
    requiredTools: [],
    preflightChecks: [],
    outputValidators: [],
  },
];
const settings: Settings = {
  language: 'en',
  theme: 'dark',
  outputDirectory: 'C:/salida \u00f1',
  namingPolicy: 'number',
  concurrency: 1,
  recoveryDirectory: '',
  recoveryLimitMb: 16,
  historyRetentionDays: 1,
  temporaryRetentionDays: 1,
  adapterPaths: {},
  whisperModel: '',
  voice: '',
  ocrPackages: ['eng'],
  reducedMotion: false,
};

beforeEach(() => {
  m.isTauri.mockReturnValue(true);
  m.open.mockReset();
  m.invoke.mockReset();
  m.invoke.mockImplementation((command: string) => {
    if (command === 'analyze_paths') return Promise.resolve([asset]);
    if (command === 'create_conversion_job') {
      return Promise.resolve({
        id: 'job',
        kind: 'txt-to-docx',
        state: 'queued',
        createdAt: '',
        updatedAt: '',
        rollbackAvailable: false,
      });
    }
    if (command === 'get_job') {
      return Promise.resolve({
        id: 'job',
        kind: 'txt-to-docx',
        state: 'completed',
        progress: 1,
        createdAt: '',
        updatedAt: '',
        rollbackAvailable: false,
      });
    }
    return Promise.resolve();
  });
});

function view() {
  return render(
    <ConvertWorkspace
      tr={(key) => t('en', key)}
      capabilities={capabilities as never}
      adapters={[]}
      settings={settings}
      onJob={vi.fn()}
    />,
  );
}

it('sends the closed Unicode payload with default collision fail', async () => {
  m.open.mockResolvedValue(asset.canonicalPath);
  view();
  await userEvent.click(screen.getByRole('button', { name: 'Choose TXT' }));
  await screen.findByText(asset.name);
  await userEvent.click(screen.getByRole('button', { name: 'Start conversion' }));
  await waitFor(() =>
    expect(m.invoke).toHaveBeenCalledWith('create_conversion_job', {
      request: {
        asset,
        outputDirectory: settings.outputDirectory,
        collision: 'fail',
        options: { preserveBlankLines: true, lineBreakMode: 'paragraph' },
      },
    }),
  );
});

it('requires explicit confirmation for replace', async () => {
  m.open.mockResolvedValue(asset.canonicalPath);
  view();
  await userEvent.click(screen.getByRole('button', { name: 'Choose TXT' }));
  await screen.findByText(asset.name);
  await userEvent.click(screen.getByText('Replace with backup'));
  expect(screen.getByRole('button', { name: 'Start conversion' })).toBeDisabled();
  await userEvent.click(screen.getByText('I confirm backup and replacement'));
  expect(screen.getByRole('button', { name: 'Start conversion' })).toBeEnabled();
  await userEvent.click(screen.getByRole('button', { name: 'Start conversion' }));
  await waitFor(() =>
    expect(m.invoke).toHaveBeenCalledWith('create_conversion_job', {
      request: expect.objectContaining({ collision: 'replace_with_confirmed_backup' }),
    }),
  );
});

it('disables unsupported routes and keeps picker and cancel failures safe', async () => {
  m.open.mockRejectedValueOnce(new Error('browser'));
  view();
  expect(screen.getByRole('button', { name: 'Pending or requires dependency' })).toBeDisabled();
  await userEvent.click(screen.getByRole('button', { name: 'Choose TXT' }));
  expect(await screen.findByRole('alert')).toBeInTheDocument();
  m.open.mockResolvedValue(asset.canonicalPath);
  m.invoke.mockImplementation((command: string) => {
    if (command === 'analyze_paths') return Promise.resolve([asset]);
    if (command === 'create_conversion_job') {
      return Promise.resolve({
        id: 'cancel-job',
        kind: 'txt-to-docx',
        state: 'queued',
        createdAt: '',
        updatedAt: '',
        rollbackAvailable: false,
      });
    }
    if (command === 'cancel_job') {
      return Promise.reject({
        code: 'CANCEL_FAILED',
        messageKey: 'error.ipc',
        safeMessage: 'Cancellation could not be completed.',
      });
    }
    return Promise.resolve();
  });
  await userEvent.click(screen.getByRole('button', { name: 'Choose TXT' }));
  await screen.findByText(asset.name);
  await userEvent.click(screen.getByRole('button', { name: 'Start conversion' }));
  await userEvent.click(await screen.findByRole('button', { name: 'Cancel conversion' }));
  expect(await screen.findByText('Cancellation could not be completed.')).toBeInTheDocument();
});

it('keeps the bundled TXT worker available and does not invoke the browser picker', async () => {
  m.isTauri.mockReturnValue(false);
  view();
  expect(screen.getAllByText('TXT to DOCX')[0].parentElement).toHaveTextContent('Executable now');
  await userEvent.click(screen.getByRole('button', { name: 'Choose TXT' }));
  expect(m.open).not.toHaveBeenCalled();
  expect(await screen.findByRole('alert')).toHaveTextContent('The local request could not be completed.');
});

it('opens output after a completed poll and clears its interval', async () => {
  const clear = vi.spyOn(window, 'clearInterval');
  m.open.mockResolvedValue('C:/input.txt');
  const mounted = view();
  await userEvent.click(screen.getByRole('button', { name: 'Choose TXT' }));
  await screen.findByText(asset.name);
  await userEvent.click(screen.getByRole('button', { name: 'Start conversion' }));
  const output = await screen.findByRole('button', { name: 'Open output' }, { timeout: 3000 });
  await userEvent.click(output);
  expect(m.invoke).toHaveBeenCalledWith('open_job_output_directory', { jobId: 'job' });
  mounted.unmount();
  expect(clear).toHaveBeenCalled();
  clear.mockRestore();
});

it('keeps a deferred job poll locked across a callback rerender and ignores its stale result', async () => {
  let resolveFirstPoll!: (value: unknown) => void;
  const firstPoll = new Promise((resolve) => {
    resolveFirstPoll = resolve;
  });
  let getJobRequests = 0;
  const completedJob = {
    id: 'job',
    kind: 'txt-to-docx',
    state: 'completed',
    progress: 1,
    createdAt: '',
    updatedAt: '',
    rollbackAvailable: false,
  };
  m.open.mockResolvedValue(asset.canonicalPath);
  m.invoke.mockImplementation((command: string) => {
    if (command === 'analyze_paths') return Promise.resolve([asset]);
    if (command === 'create_conversion_job') {
      return Promise.resolve({ ...completedJob, state: 'queued', progress: 0 });
    }
    if (command === 'get_job') {
      getJobRequests += 1;
      return getJobRequests === 1 ? firstPoll : Promise.resolve(completedJob);
    }
    return Promise.resolve();
  });
  const firstOnJob = vi.fn();
  const secondOnJob = vi.fn();
  const rendered = render(
    <ConvertWorkspace
      tr={(key) => t('en', key)}
      capabilities={capabilities as never}
      adapters={[]}
      settings={settings}
      onJob={firstOnJob}
    />,
  );
  await userEvent.click(screen.getByRole('button', { name: 'Choose TXT' }));
  await screen.findByText(asset.name);
  await userEvent.click(screen.getByRole('button', { name: 'Start conversion' }));
  firstOnJob.mockClear();
  await waitFor(() => expect(getJobRequests).toBe(1), { timeout: 1500 });

  rendered.rerender(
    <ConvertWorkspace
      tr={(key) => t('en', key)}
      capabilities={capabilities as never}
      adapters={[]}
      settings={settings}
      onJob={secondOnJob}
    />,
  );
  await new Promise<void>((resolve) => window.setTimeout(resolve, 1100));
  expect(getJobRequests).toBe(1);

  resolveFirstPoll(completedJob);
  await new Promise<void>((resolve) => window.setTimeout(resolve, 100));
  expect(screen.queryByRole('button', { name: 'Open output' })).not.toBeInTheDocument();
  expect(firstOnJob).not.toHaveBeenCalled();
  expect(secondOnJob).not.toHaveBeenCalled();

  await waitFor(() => expect(getJobRequests).toBe(2), { timeout: 1500 });
  expect(await screen.findByRole('button', { name: 'Open output' })).toBeInTheDocument();
  expect(secondOnJob).toHaveBeenCalledWith(completedJob);
});
