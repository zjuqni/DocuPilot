import { afterEach, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import catalog from '../src/capabilities.json';
import { SettingsWorkspace } from '../src/features/settings/SettingsWorkspace';
import { t } from '../src/i18n';
import type { Settings } from '../src/types/domain';

afterEach(() => vi.restoreAllMocks());
const setup = (capabilities: string[]) => {
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Windows NT 10.0');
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
      adapters={[{ id: 'docupilot', capabilities, safeCommand: '', checkedAt: '', status: 'available' }]}
      onSave={vi.fn()}
    />,
  );
};
const routes = catalog.capabilities.map((c) => c.id);
it('reports the full Windows catalog without a downloader', () => {
  setup([...routes, 'ocr']);
  expect(screen.getByText(t('es', 'settings.engineInfo'))).toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Instalar motores' })).toBeNull();
});
it('reports missing OCR even when all conversion routes are present', () => {
  setup(routes);
  expect(screen.getByText(t('es', 'settings.engineMissing'))).toBeInTheDocument();
});
it('reports an incomplete Windows installation', () => {
  setup(['ocr', ...routes.slice(1)]);
  expect(screen.getByText(t('es', 'settings.engineMissing'))).toBeInTheDocument();
});
