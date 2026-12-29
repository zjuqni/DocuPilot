import { afterEach, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { SettingsWorkspace } from '../src/features/settings/SettingsWorkspace';
import { t } from '../src/i18n';
import type { Settings } from '../src/types/domain';

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), stop: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke: mocks.invoke, isTauri: () => true }));
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => mocks.stop }));

afterEach(() => {
  vi.restoreAllMocks();
  vi.clearAllMocks();
});
const setup = (approved: boolean) => {
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Windows NT 10.0');
  vi.spyOn(window, 'confirm').mockReturnValue(approved);
  const onRefresh = vi.fn().mockResolvedValue(undefined);
  render(
    <SettingsWorkspace
      settings={
        {
          language: 'es',
          theme: 'system',
          ocrPackages: [],
          adapterPaths: {},
          outputDirectory: '',
          recoveryDirectory: '',
          voice: '',
          whisperModel: '',
          reducedMotion: false,
          concurrency: 1,
          historyRetentionDays: 30,
          temporaryRetentionDays: 7,
          recoveryLimitMb: 512,
          namingPolicy: 'number',
        } as Settings
      }
      tr={(k) => t('es', k)}
      adapters={[]}
      onSave={vi.fn()}
      onRefresh={onRefresh}
    />,
  );
  return { onRefresh, button: screen.getByRole('button', { name: 'Instalar motores' }) };
};
it('leaves installation and network access off when declined', async () => {
  const { button } = setup(false);
  await userEvent.click(button);
  expect(mocks.invoke).not.toHaveBeenCalled();
});
it('refreshes Windows tools only after setup succeeds', async () => {
  const { button, onRefresh } = setup(true);
  mocks.invoke.mockResolvedValueOnce(undefined);
  await userEvent.click(button);
  expect(mocks.invoke).toHaveBeenCalledWith('install_engines', undefined);
  expect(onRefresh).toHaveBeenCalledOnce();
  expect(screen.getByText(t('es', 'settings.installed'))).toHaveAttribute('role', 'status');
  expect(mocks.stop).toHaveBeenCalledOnce();
});
it('supports retry after a failed download', async () => {
  const { button, onRefresh } = setup(true);
  mocks.invoke.mockRejectedValueOnce(new Error('offline'));
  await userEvent.click(button);
  expect(screen.getByText(t('es', 'settings.installFailed'))).toHaveAttribute('role', 'status');
  expect(onRefresh).not.toHaveBeenCalled();
  expect(button).toBeEnabled();
  expect(mocks.stop).toHaveBeenCalledOnce();
});
