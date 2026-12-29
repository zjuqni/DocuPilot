import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, vi } from 'vitest';
const mocks = vi.hoisted(() => ({ open: vi.fn(), isTauri: vi.fn() }));
const open = mocks.open;
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: mocks.open }));
vi.mock('@tauri-apps/api/core', () => ({ isTauri: mocks.isTauri }));
import { SettingsWorkspace } from '../src/features/settings/SettingsWorkspace';
import { t } from '../src/i18n';
import type { Settings } from '../src/types/domain';

const settings: Settings = {
  language: 'en',
  theme: 'system',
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
  ocrPackages: ['eng'],
  reducedMotion: false,
};
describe('Settings workspace', () => {
  beforeEach(() => {
    open.mockReset();
    mocks.isTauri.mockReturnValue(true);
  });
  it('renders every DTO control and saves a numeric-safe local draft', async () => {
    const save = vi.fn().mockResolvedValue(settings);
    render(
      <SettingsWorkspace
        tr={(key) => t('en', key)}
        settings={{ ...settings }}
        adapters={[{ id: 'office', status: 'available', capabilities: [], safeCommand: 'safe', checkedAt: 'now' }]}
        onSave={save}
      />,
    );
    for (const label of [
      'Language',
      'Theme',
      'Output directory',
      'Naming policy',
      'Concurrent processes',
      'Recovery directory',
      'Recovery limit (MB)',
      'History (days)',
      'Temporary files (days)',
      'Whisper model',
      'Voice',
      'OCR packages (comma separated)',
      'Reduce motion',
    ])
      expect(screen.getByText(label)).toBeInTheDocument();
    const concurrency = screen.getByLabelText('Concurrent processes');
    await userEvent.clear(concurrency);
    await userEvent.type(concurrency, 'not-a-number');
    await userEvent.click(screen.getByRole('button', { name: 'Save settings' }));
    expect(save).toHaveBeenCalledWith(expect.objectContaining({ concurrency: 1 }));
  });
  it('uses directory and file picker modes and clears an adapter path', async () => {
    open.mockResolvedValueOnce('C:/output').mockResolvedValueOnce('C:/tool.exe');
    render(
      <SettingsWorkspace
        tr={(key) => t('en', key)}
        settings={{ ...settings }}
        adapters={[{ id: 'office', status: 'available', capabilities: [], safeCommand: 'safe', checkedAt: 'now' }]}
        onSave={vi.fn()}
      />,
    );
    await userEvent.click(screen.getAllByRole('button', { name: 'Choose directory' })[0]);
    expect(open).toHaveBeenCalledWith({ directory: true, multiple: false });
    await userEvent.click(screen.getByRole('button', { name: 'Choose executable' }));
    expect(open).toHaveBeenLastCalledWith({ directory: false, multiple: false });
    await userEvent.click(screen.getByRole('button', { name: 'Clear path' }));
    expect(screen.getByText('No custom path')).toBeInTheDocument();
  });
  it('localizes adapter statuses instead of rendering protocol identifiers', () => {
    const { rerender } = render(
      <SettingsWorkspace
        tr={(key) => t('en', key)}
        settings={{ ...settings }}
        adapters={[
          { id: 'tool', status: 'requires-installation', capabilities: [], safeCommand: 'safe', checkedAt: 'now' },
        ]}
        onSave={vi.fn()}
      />,
    );
    expect(screen.getByText('Requires installation')).toBeInTheDocument();
    expect(screen.queryByText('requires-installation')).not.toBeInTheDocument();
    rerender(
      <SettingsWorkspace
        tr={(key) => t('es', key)}
        settings={{ ...settings, language: 'es' }}
        adapters={[{ id: 'tool', status: 'available', capabilities: [], safeCommand: 'safe', checkedAt: 'now' }]}
        onSave={vi.fn()}
      />,
    );
    expect(screen.getByText('Disponible')).toBeInTheDocument();
  });
  it('restores the exact safe draft after a structured error and announces successful save', async () => {
    const safe = { ...settings, language: 'es' as const, concurrency: 4, outputDirectory: 'safe-output' };
    const save = vi
      .fn()
      .mockRejectedValueOnce({
        code: 'SETTINGS_INVALID',
        messageKey: 'settings.invalid',
        safeMessage: 'ignored',
        details: { field: 'concurrency', restoreSafeValue: safe },
      })
      .mockResolvedValueOnce(safe);
    render(<SettingsWorkspace tr={(key) => t('en', key)} settings={{ ...settings }} adapters={[]} onSave={save} />);
    await userEvent.click(screen.getByRole('button', { name: 'Save settings' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('The value is invalid. Restore the safe value.');
    await userEvent.click(screen.getByRole('button', { name: 'Restore safe value' }));
    expect(screen.getByLabelText('Concurrent processes')).toHaveValue(4);
    await userEvent.click(screen.getByRole('button', { name: 'Save settings' }));
    expect(save).toHaveBeenLastCalledWith(safe);
    expect(await screen.findByText('Settings saved locally.')).toBeInTheDocument();
  });
  it('uses an unknown error safe fallback without rendering sensitive details', async () => {
    const save = vi.fn().mockRejectedValue({
      code: 'UNKNOWN',
      messageKey: 'unknown.key',
      safeMessage: 'A safe fallback',
      details: { path: 'C:/sensitive/private.pdf' },
    });
    render(<SettingsWorkspace tr={(key) => t('en', key)} settings={{ ...settings }} adapters={[]} onSave={save} />);
    await userEvent.click(screen.getByRole('button', { name: 'Save settings' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('A safe fallback');
    expect(screen.queryByText('C:/sensitive/private.pdf')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Restore safe value' })).not.toBeInTheDocument();
  });
  it('contains directory and executable picker rejections behind a localized safe error', async () => {
    open.mockRejectedValue(new Error('C:/sensitive/picker failure'));
    render(
      <SettingsWorkspace
        tr={(key) => t('en', key)}
        settings={{ ...settings }}
        adapters={[{ id: 'office', status: 'available', capabilities: [], safeCommand: 'safe', checkedAt: 'now' }]}
        onSave={vi.fn()}
      />,
    );
    await userEvent.click(screen.getAllByRole('button', { name: 'Choose directory' })[0]);
    expect(await screen.findByRole('alert')).toHaveTextContent('The local request could not be completed.');
    await userEvent.click(screen.getByRole('button', { name: 'Choose executable' }));
    expect(screen.getByRole('alert')).toHaveTextContent('The local request could not be completed.');
    expect(screen.queryByText('C:/sensitive/picker failure')).not.toBeInTheDocument();
  });
  it('does not invoke pickers in a browser preview', async () => {
    mocks.isTauri.mockReturnValue(false);
    render(<SettingsWorkspace tr={(key) => t('en', key)} settings={{ ...settings }} adapters={[]} onSave={vi.fn()} />);
    await userEvent.click(screen.getAllByRole('button', { name: 'Choose directory' })[0]);
    expect(open).not.toHaveBeenCalled();
    expect(await screen.findByRole('alert')).toHaveTextContent('The local request could not be completed.');
  });
});
