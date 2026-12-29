import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  add: vi.fn(),
  remove: vi.fn(),
  listener: undefined as ((event: MediaQueryListEvent) => void) | undefined,
}));
vi.mock('@tauri-apps/api/core', () => ({ invoke: mocks.invoke, isTauri: () => false }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));
vi.mock('@tauri-apps/api/webview', () => ({
  getCurrentWebview: () => ({ onDragDropEvent: vi.fn().mockResolvedValue(vi.fn()) }),
}));
import { App } from '../src/app/App';
import { useSession } from '../src/stores/session';

let settings = {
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
  ocrPackages: [],
  reducedMotion: false,
};
let dark = true;
beforeEach(() => {
  useSession.setState({ section: 'home', locale: 'en', selectedRoot: null });
  dark = true;
  mocks.add.mockReset();
  mocks.remove.mockReset();
  window.matchMedia = vi.fn().mockImplementation(() => ({
    get matches() {
      return dark;
    },
    addEventListener: mocks.add.mockImplementation((_name, handler) => {
      mocks.listener = handler;
    }),
    removeEventListener: mocks.remove,
    media: '',
    onchange: null,
    addListener: vi.fn(),
    removeListener: vi.fn(),
    dispatchEvent: vi.fn(),
  }));
  mocks.invoke.mockImplementation((command: string, args?: { settings?: typeof settings }) =>
    command === 'get_settings'
      ? Promise.resolve(settings)
      : command === 'save_settings'
        ? Promise.resolve(args?.settings)
        : command === 'list_capabilities' || command === 'detect_adapters' || command === 'list_jobs'
          ? Promise.resolve([])
          : Promise.resolve(),
  );
});
describe('theme resolution', () => {
  it('follows system changes and cleans its listener', async () => {
    settings = { ...settings, theme: 'system', reducedMotion: true };
    const view = render(<App />);
    const shell = await waitFor(() => view.container.querySelector('.shell') as HTMLElement);
    await waitFor(() => expect(shell.dataset.theme).toBe('dark'));
    expect(shell.dataset.reducedMotion).toBe('true');
    dark = false;
    await act(async () => {
      mocks.listener?.({ matches: false } as MediaQueryListEvent);
    });
    await waitFor(() => expect(shell.dataset.theme).toBe('light'));
    view.unmount();
    expect(mocks.remove).toHaveBeenCalled();
  });
  it('keeps explicit themes despite system changes', async () => {
    settings = { ...settings, theme: 'dark', reducedMotion: false };
    const view = render(<App />);
    const shell = await waitFor(() => view.container.querySelector('.shell') as HTMLElement);
    await waitFor(() => expect(shell.dataset.theme).toBe('dark'));
    dark = false;
    await act(async () => {
      mocks.listener?.({ matches: false } as MediaQueryListEvent);
    });
    expect(shell.dataset.theme).toBe('dark');
    view.unmount();
    settings = { ...settings, theme: 'light' };
    const light = render(<App />);
    await waitFor(() => expect(light.container.querySelector('.shell')?.getAttribute('data-theme')).toBe('light'));
    light.unmount();
  });
  it('synchronizes the document language after settings initialization and save', async () => {
    settings = { ...settings, language: 'es' };
    useSession.setState({ section: 'settings', locale: 'en' });
    render(<App />);
    await waitFor(() => expect(document.documentElement.lang).toBe('es'));
    await userEvent.selectOptions(screen.getByLabelText('Idioma'), 'en');
    await userEvent.click(screen.getByRole('button', { name: 'Guardar ajustes' }));
    await waitFor(() => expect(document.documentElement.lang).toBe('en'));
  });
  it('maintains contrast for principal monochrome tokens in both themes', () => {
    const css = readFileSync(resolve(process.cwd(), 'src/styles/index.css'), 'utf8');
    const tokenBlock = (marker: string) => css.split(marker)[1]?.split('}')[0] ?? '';
    const tokens = (marker: string) =>
      Object.fromEntries(
        [...tokenBlock(marker).matchAll(/--([\w-]+):\s*(#[0-9a-f]{3,6})/gi)].map((match) => [match[1], match[2]]),
      );
    const luminance = (hex: string) => {
      const normalized = hex.length === 4 ? `#${[...hex.slice(1)].map((value) => value.repeat(2)).join('')}` : hex;
      const channels =
        normalized
          .slice(1)
          .match(/../g)
          ?.map((value) => Number.parseInt(value, 16) / 255) ?? [];
      return channels.reduce(
        (sum, channel, index) =>
          sum +
          [0.2126, 0.7152, 0.0722][index] * (channel <= 0.03928 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4),
        0,
      );
    };
    const contrast = (first: string, second: string) => {
      const [light, dark] = [luminance(first), luminance(second)].sort((a, b) => b - a);
      return (light + 0.05) / (dark + 0.05);
    };
    for (const marker of ['.shell {', ".shell[data-theme='light'] {"]) {
      const theme = tokens(marker) as Record<string, string>;
      expect(css).toContain(marker);
      expect(theme).toEqual(
        expect.objectContaining({
          background: expect.any(String),
          'text-primary': expect.any(String),
          'text-secondary': expect.any(String),
          'focus-ring': expect.any(String),
          'border-strong': expect.any(String),
          'surface-1': expect.any(String),
        }),
      );
      expect(contrast(theme['text-primary'], theme.background)).toBeGreaterThanOrEqual(4.5);
      expect(contrast(theme['text-secondary'], theme.background)).toBeGreaterThanOrEqual(4.5);
      expect(contrast(theme['focus-ring'], theme.background)).toBeGreaterThanOrEqual(3);
      expect(contrast(theme['border-strong'], theme['surface-1'])).toBeGreaterThanOrEqual(3);
    }
  });
});
