import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const mocks = vi.hoisted(() => ({
  isTauri: vi.fn(),
  open: vi.fn(),
  invoke: vi.fn(),
  onDragDropEvent: vi.fn(),
  unlisten: vi.fn(),
  dropHandler: undefined as ((event: { payload: { type: string; paths?: string[] } }) => void) | undefined,
}));

vi.mock('@tauri-apps/plugin-dialog', () => ({ open: mocks.open }));
vi.mock('@tauri-apps/api/webview', () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: mocks.onDragDropEvent.mockImplementation(async (handler) => {
      mocks.dropHandler = handler;
      return mocks.unlisten;
    }),
  }),
}));
vi.mock('@tauri-apps/api/core', () => ({ invoke: mocks.invoke, isTauri: mocks.isTauri }));

import { App } from '../src/app/App';
import { useSession } from '../src/stores/session';

const asset = {
  id: 'asset-1',
  canonicalPath: 'C:/private/report.pdf',
  name: 'report.pdf',
  extension: 'pdf',
  detectedMime: 'application/pdf',
  size: 1536,
  modifiedAt: '2026-01-01T00:00:00Z',
  hash: 'hash',
  safeMetadata: {},
};
const capabilities = [
  {
    id: 'cap-a',
    displayNameKey: 'cap.docxToPdf',
    category: 'document',
    inputFormats: ['docx'],
    outputFormats: ['pdf'],
    adapterId: 'office',
    fidelity: 'lossless',
    optionsSchema: {},
    requiredTools: [],
    preflightChecks: [],
    outputValidators: [],
  },
  {
    id: 'cap-b',
    displayNameKey: 'cap.pdfToTxt',
    category: 'document',
    inputFormats: ['pdf'],
    outputFormats: ['txt'],
    adapterId: 'pdf',
    fidelity: 'lossless',
    optionsSchema: {},
    requiredTools: [],
    preflightChecks: [],
    outputValidators: [],
  },
  {
    id: 'cap-c',
    displayNameKey: 'cap.mp3ToWav',
    category: 'audio',
    inputFormats: ['mp3'],
    outputFormats: ['wav'],
    adapterId: 'audio',
    fidelity: 'lossless',
    optionsSchema: {},
    requiredTools: [],
    preflightChecks: [],
    outputValidators: [],
  },
  {
    id: 'txt-to-docx',
    displayNameKey: 'cap.txtToDocx',
    category: 'document',
    inputFormats: ['txt'],
    outputFormats: ['docx'],
    adapterId: 'python-worker',
    fidelity: 'structural',
    optionsSchema: {},
    requiredTools: ['python-worker'],
    preflightChecks: [],
    outputValidators: [],
  },
];
const matrixCapabilities = Array.from({ length: 50 }, (_, index) =>
  index === 0
    ? capabilities[3]
    : {
        ...capabilities[0],
        id: `route-${index}`,
        adapterId: index % 2 ? 'office' : 'pdf',
      },
);
let adapters = [
  { id: 'office', status: 'available', capabilities: ['cap-a'], safeCommand: 'safe', checkedAt: 'now' },
  { id: 'pdf', status: 'error', capabilities: ['cap-b'], safeCommand: 'safe', checkedAt: 'now' },
];
let outputDirectory = '';

function settings() {
  return {
    language: 'en',
    theme: 'dark',
    outputDirectory,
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
  };
}

beforeEach(() => {
  useSession.setState({ section: 'home', locale: 'en', selectedRoot: null, queueOpen: false, sidebarCollapsed: false });
  mocks.open.mockReset();
  mocks.invoke.mockReset();
  mocks.isTauri.mockReturnValue(true);
  mocks.onDragDropEvent.mockClear();
  mocks.unlisten.mockClear();
  mocks.dropHandler = undefined;
  adapters = [
    { id: 'office', status: 'available', capabilities: ['cap-a'], safeCommand: 'safe', checkedAt: 'now' },
    { id: 'pdf', status: 'error', capabilities: ['cap-b'], safeCommand: 'safe', checkedAt: 'now' },
  ];
  outputDirectory = '';
  mocks.invoke.mockImplementation((command: string, args?: { paths?: string[] }) => {
    if (command === 'list_capabilities') return Promise.resolve(matrixCapabilities);
    if (command === 'detect_adapters') return Promise.resolve(adapters);
    if (command === 'list_jobs') return Promise.resolve([]);
    if (command === 'get_settings') return Promise.resolve(settings());
    if (command === 'analyze_paths') return Promise.resolve([asset]);
    if (command === 'open_output_directory') return Promise.resolve();
    return Promise.resolve(args);
  });
});

describe('Home workspace', () => {
  it('analyzes picker files and renders safe FileCards with a live success count', async () => {
    mocks.open.mockResolvedValue(['C:/private/report.pdf']);
    render(<App />);
    await userEvent.click(await screen.findByRole('button', { name: 'Choose files to analyze' }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith('analyze_paths', { paths: ['C:/private/report.pdf'] }),
    );
    expect(await screen.findByText('report.pdf')).toBeInTheDocument();
    expect(screen.getByText('application/pdf')).toBeInTheDocument();
    expect(screen.getByRole('status')).toHaveTextContent('1 files analyzed.');
  });

  it('subscribes to native drops, reuses analysis, and unlistens on unmount', async () => {
    const view = render(<App />);
    await waitFor(() => expect(mocks.dropHandler).toBeTypeOf('function'));
    mocks.dropHandler?.({ payload: { type: 'drop', paths: ['C:/private/report.pdf'] } });
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith('analyze_paths', { paths: ['C:/private/report.pdf'] }),
    );
    view.unmount();
    expect(mocks.unlisten).toHaveBeenCalledOnce();
  });

  it('opens the cleaner with the selected folder without scanning it', async () => {
    mocks.open.mockResolvedValue('C:/private/Payroll');
    render(<App />);
    await userEvent.click(await screen.findByRole('button', { name: 'Choose folder' }));
    expect(await screen.findByText('C:/private/Payroll')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Clean' })).toHaveAttribute('aria-current', 'page');
    expect(mocks.invoke.mock.calls.some(([cmd]) => cmd === 'scan_folder')).toBe(false);
    expect(useSession.getState().selectedRoot).toBe('C:/private/Payroll');
  });

  it('counts execution readiness from the shared route matrix, not adapter detection', async () => {
    render(<App />);
    await screen.findByText('Capability summary');
    expect(screen.getByText('Executable now').parentElement).toHaveTextContent('Executable now1');
    expect(screen.getByText('Not executable').parentElement).toHaveTextContent('Not executable49');
    expect(screen.getByText('Execution error').parentElement).toHaveTextContent('Execution error0');
    adapters = [
      { id: 'office', status: 'available', capabilities: ['cap-a', 'cap-b'], safeCommand: 'safe', checkedAt: 'later' },
    ];
    await userEvent.click(screen.getByRole('button', { name: 'Detect dependencies again' }));
    await waitFor(() => expect(screen.getByText('Not executable').parentElement).toHaveTextContent('Not executable49'));
    expect(screen.getByText('Execution error').parentElement).toHaveTextContent('Execution error0');
  });

  it('keeps the 50-route Home summary and Convert explorer in agreement', async () => {
    render(<App />);
    await screen.findByText('Capability summary');
    expect(screen.getByText('Executable now').parentElement).toHaveTextContent('1');
    expect(screen.getByText('Not executable').parentElement).toHaveTextContent('49');
    await userEvent.click(screen.getAllByRole('button', { name: 'Convert' })[0]);
    await waitFor(() => expect(document.querySelectorAll('.route-grid .capability')).toHaveLength(50));
    expect(document.querySelectorAll('.route-grid .status-marker[data-status="ready"]')).toHaveLength(1);
    expect(document.querySelectorAll('.route-grid button:disabled')).toHaveLength(49);
  });

  it('enables all five local tools on Home', async () => {
    render(<App />);
    const convert = (await screen.findAllByRole('button', { name: 'Convert' }))[1];
    expect(convert).toBeEnabled();
    await userEvent.click(convert);
    expect(await screen.findByText('Conversion routes')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Home' }));
    for (const button of ['Forms', 'Clean', 'Read', 'Compare']) {
      expect((await screen.findAllByRole('button', { name: button }))[1]).toBeEnabled();
    }
  });

  it('disables empty output and invokes the local command only when configured', async () => {
    const view = render(<App />);
    const disabled = await screen.findByRole('button', { name: 'Open output folder' });
    expect(disabled).toBeDisabled();
    expect(screen.getByText('Configure an output folder in Settings.')).toBeInTheDocument();
    view.unmount();
    outputDirectory = 'C:/output';
    render(<App />);
    const enabled = await screen.findByRole('button', { name: 'Open output folder' });
    expect(enabled).toBeEnabled();
    await userEvent.click(enabled);
    expect(mocks.invoke).toHaveBeenCalledWith('open_output_directory', undefined);
  });

  it('keeps structured analysis errors visible as an alert', async () => {
    mocks.open.mockResolvedValue(['C:/private/report.pdf']);
    mocks.invoke.mockImplementation((command: string) =>
      command === 'analyze_paths'
        ? Promise.reject({ code: 'ANALYSIS_FAILED', messageKey: 'error.ipc', safeMessage: 'C:/private/report.pdf' })
        : command === 'list_capabilities'
          ? Promise.resolve(capabilities)
          : command === 'detect_adapters'
            ? Promise.resolve(adapters)
            : command === 'list_jobs'
              ? Promise.resolve([])
              : Promise.resolve(settings()),
    );
    render(<App />);
    await userEvent.click(await screen.findByRole('button', { name: 'Choose files to analyze' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('The local request could not be completed.');
    expect(screen.queryByText('C:/private/report.pdf')).not.toBeInTheDocument();
  });

  it('keeps picker and dependency actions safe in a browser preview', async () => {
    mocks.isTauri.mockReturnValue(false);
    render(<App />);
    await screen.findByText('What do you need to do?');
    mocks.open.mockClear();
    mocks.invoke.mockClear();

    await userEvent.click(screen.getByRole('button', { name: 'Choose files to analyze' }));
    await userEvent.click(screen.getByRole('button', { name: 'Choose folder' }));
    await userEvent.click(screen.getByRole('button', { name: 'Detect dependencies again' }));

    expect(mocks.open).not.toHaveBeenCalled();
    expect(mocks.invoke).not.toHaveBeenCalled();
    expect(await screen.findByRole('alert')).toHaveTextContent('The local request could not be completed.');
  });
});
