import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { BatchNames } from '../src/features/BatchNames';
import { t } from '../src/i18n';
import type { Tr } from '../src/lib/tools';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke, isTauri: () => false }));
const tr: Tr = (k) => t('es', k);
const paths = ['/tmp/a.txt'];
const apply = () => screen.queryByRole('button', { name: tr('names.apply') });
async function preview(conflict = false) {
  const user = userEvent.setup();
  const refresh = vi.fn();
  invoke.mockReset().mockImplementation(async (command: string) => {
    if (command === 'preview_names')
      return {
        token: conflict ? null : 'one-use',
        changes: 1,
        rows: [{ source: paths[0], destination: '/tmp/Documentos/a.txt', size: 1, conflict }],
      };
    return [];
  });
  render(<BatchNames initial={paths} tr={tr} refresh={refresh} />);
  await user.click(screen.getByRole('button', { name: tr('names.preview') }));
  expect(invoke).toHaveBeenCalledWith('preview_names', { paths, pattern: '{name}', group: 'type' });
  return { user, refresh };
}
it('requires explicit confirmation and submits only the approved token', async () => {
  const { user, refresh } = await preview();
  await user.click(apply()!);
  expect(invoke.mock.calls.map(([cmd]) => cmd)).not.toContain('apply_names');
  await user.click(apply()!);
  expect(invoke).toHaveBeenCalledWith('apply_names', { token: 'one-use' });
  expect(refresh).toHaveBeenCalledOnce();
  expect(apply()).toBeNull();
});
it('invalidates a pending confirmation on a pattern change', async () => {
  const { user } = await preview();
  await user.click(apply()!);
  await user.click(screen.getByRole('button', { name: '{counter}' }));
  expect(apply()).toBeNull();
  expect(screen.queryByText(tr('names.confirm'))).toBeNull();
});
it('blocks the whole batch when a destination is occupied', async () => {
  await preview(true);
  expect(screen.getByRole('alert')).toHaveTextContent(tr('names.blocked'));
  expect(apply()).toBeNull();
});
