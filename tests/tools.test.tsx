import { render, screen, waitFor, act } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { DocumentTools } from '../src/features/DocumentTools';
import { t } from '../src/i18n';
import { IpcError } from '../src/lib/ipc';
import { tools, type Result } from '../src/lib/tools';
import { capabilities } from '../src/capabilities.json';
import type { Job, Settings } from '../src/types/domain';

afterEach(() => vi.restoreAllMocks());
function setup(id: string, count = 1) {
  const cap = capabilities.find((c) => c.id === id)!;
  const extension = cap.inputFormats[0];
  const files = Array.from({ length: count }, (_, i) => ({
    id: String(i),
    canonicalPath: '/tmp/' + i + '.' + extension,
    name: i + '.' + extension,
    extension,
    detectedMime: '',
    size: 3,
    modifiedAt: '',
    hash: '',
    safeMetadata: {},
  }));
  const run = vi.spyOn(tools, 'run').mockResolvedValue({ job: { id: '1' } as Job });
  render(
    <DocumentTools
      kind="convert"
      tr={(k) => t('es', k)}
      initial={files}
      active
      settings={{ namingPolicy: 'ask', concurrency: 1 } as Settings}
      capabilities={[cap]}
      adapters={[
        { id: 'docupilot', status: 'available', capabilities: [id, 'wav-to-mp3'], safeCommand: '', checkedAt: '' },
      ]}
      locale="es"
      refresh={vi.fn()}
      onJob={vi.fn()}
    />,
  );
  const user = userEvent.setup();
  return { run, user, start: () => user.click(screen.getByRole('button', { name: t('es', 'convert.start') })) };
}
it('passes subtitle format and language to the local worker', async () => {
  const { user, start, run } = setup('audio-to-text');
  await user.selectOptions(screen.getByLabelText('Formato de transcripción'), 'srt');
  await user.selectOptions(screen.getByLabelText('Idioma'), 'eng');
  await start();
  expect(run.mock.calls[0][3]).toMatchObject({ lang: 'eng', transcript: 'srt' });
});
it('offers MP3 for direct speech conversion', async () => {
  const { user, start, run } = setup('text-to-audio');
  await user.selectOptions(screen.getByLabelText('Formato de audio'), 'mp3');
  await start();
  expect(run.mock.calls[0][3]).toMatchObject({ voiceFormat: 'mp3' });
});
it.each([false, true])('only numbers an existing output with confirmation %s', async (approved) => {
  const { run, start } = setup('txt-to-pdf');
  const ask = vi.spyOn(window, 'confirm').mockReturnValue(approved);
  run.mockRejectedValueOnce(new IpcError({ code: 'COLLISION', safeMessage: '', messageKey: '' }));
  await start();
  expect(ask).toHaveBeenCalledOnce();
  expect(run).toHaveBeenCalledTimes(approved ? 2 : 1);
  if (approved) expect(run.mock.calls[1][3]).toMatchObject({ numbered: true });
});
it('holds pending files while a batch is paused', async () => {
  const { user, run, start } = setup('txt-to-pdf', 2);
  let finish!: (value: Result) => void;
  run.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  await start();
  await user.click(screen.getByText(t('es', 'tool.pauseBatch')));
  await act(async () => finish({ job: { id: 'first' } as Job }));
  expect(run).toHaveBeenCalledOnce();
  await user.click(screen.getByText(t('es', 'tool.resumeBatch')));
  await waitFor(() => expect(run).toHaveBeenCalledTimes(2));
});
it('sends a selective page rotation as a single PDF operation', async () => {
  const { user, run } = setup('pdf-to-txt');
  const name = t('es', 'tool.rotate');
  await user.click(screen.getByRole('button', { name }));
  await user.selectOptions(screen.getByLabelText(t('es', 'tool.angle')), '270');
  await user.type(screen.getByLabelText(t('es', 'tool.rotatePages')), '2-4, 7');
  await user.click(screen.getAllByRole('button', { name }).at(-1)!);
  expect(run.mock.calls[0][0]).toBe('rotate');
  expect(run.mock.calls[0][3]).toMatchObject({ rotation: 270, range: '2-4, 7' });
});
it('requires a block size between 1 and 300 to split a PDF', async () => {
  const { user, run } = setup('pdf-to-txt');
  const name = t('es', 'tool.split');
  await user.click(screen.getByRole('button', { name }));
  const block = screen.getByLabelText(t('es', 'tool.blockSize'));
  const start = screen.getAllByRole('button', { name }).at(-1)!;
  await user.clear(block);
  await user.type(block, '301');
  expect(start).toBeDisabled();
  await user.clear(block);
  await user.type(block, '3');
  await user.click(start);
  expect(run.mock.calls[0][0]).toBe('split');
  expect(run.mock.calls[0][3]).toMatchObject({ blockSize: 3 });
});
it('groups the ordered images into one PDF request', async () => {
  const { user, run } = setup('png-to-jpg', 2);
  const name = t('es', 'tool.images-pdf');
  await user.click(screen.getByRole('button', { name }));
  await user.click(screen.getAllByRole('button', { name }).at(-1)!);
  expect(run).toHaveBeenCalledOnce();
  expect(run.mock.calls[0][0]).toBe('images-pdf');
  expect(run.mock.calls[0][1].map((f) => f.name)).toEqual(['0.png', '1.png']);
});
