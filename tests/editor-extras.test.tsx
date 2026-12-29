import { Profile } from '../src/features/Profile';
import { createRef } from 'react';
import { act, fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, afterEach, expect, it, vi } from 'vitest';
import { FormEditor } from '../src/features/FormEditor';
import { ReaderSearch } from '../src/features/ReaderSearch';
import { t } from '../src/i18n';
import type { Tr, Result } from '../src/lib/tools';
import { useSession } from '../src/stores/session';

const tr: Tr = (key) => t('es', key);
const renderPage = (page = 1, run = vi.fn(), proof = false, busy = false) => (
  <FormEditor
    tr={tr}
    data={{ job: { id: 'test' } as Result['job'], fields: [], formPage: page, pageCount: 8, preview: 'AA==', proof }}
    valid
    busy={busy}
    run={run}
  />
);

beforeEach(() => useSession.setState({ locale: 'es' }));
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});
it('counts exact and case-insensitive matches and searches without replacing a selection', async () => {
  const editor = createRef<HTMLTextAreaElement>();
  const text = 'Casa casa casas';
  render(
    <>
      <ReaderSearch active tr={tr} text={text} editor={editor} />
      <textarea ref={editor} defaultValue={text} />
    </>,
  );
  const user = userEvent.setup();
  await user.type(screen.getByRole('searchbox'), 'casa{Enter}');
  expect(screen.getByRole('status')).toHaveTextContent('1 / 3');
  await user.keyboard('{F3}');
  expect(editor.current?.selectionStart).toBe(5);
  await user.keyboard('{Shift>}{F3}{/Shift}');
  expect(editor.current?.selectionStart).toBe(0);
  await user.click(screen.getByRole('button', { name: 'Distinguir mayúsculas' }));
  await user.click(screen.getByLabelText(tr('tool.nextMatch')));
  expect(editor.current?.selectionStart).toBe(5);
  expect(screen.getByRole('status')).toHaveTextContent('1 / 2');
  expect(editor.current?.value).toBe(text);
});
it('undoes edits on one page without dropping later additions on another', async () => {
  const run = vi.fn();
  const { rerender } = render(renderPage(1, run));
  const user = userEvent.setup();
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
    measureText: () => ({ width: 210 }),
  } as unknown as CanvasRenderingContext2D);
  const add = async (value: string) => {
    await user.click(screen.getByText(tr('form.addText')));
    await user.type(screen.getByLabelText(tr('form.content')), value);
  };
  await add('Ana');
  await user.selectOptions(screen.getByLabelText('Ir a página'), '8');
  expect(run).toHaveBeenLastCalledWith('fields', expect.objectContaining({ formPage: 8 }));
  rerender(renderPage(8, run));
  await add('Sol');
  rerender(renderPage(1, run));
  await user.click(screen.getByLabelText('Deshacer en esta página'));
  expect(screen.getByText(tr('tool.fill'))).toBeDisabled();
  await user.click(screen.getByLabelText('Rehacer en esta página'));
  await user.click(screen.getByText(tr('tool.fill')));
  expect(run).toHaveBeenLastCalledWith('fill', {
    marks: expect.arrayContaining([
      expect.objectContaining({ page: 1, value: 'Ana' }),
      expect.objectContaining({ page: 8, value: 'Sol' }),
    ]),
  });
});
it('cannot add marks through SVG while rendering or in proof view', async () => {
  const user = userEvent.setup();
  const { container, rerender } = render(renderPage(1, vi.fn(), false, true));
  fireEvent.pointerDown(container.querySelector('svg.paper image')!, { button: 0, isPrimary: true });
  expect(screen.queryByLabelText(tr('form.content'))).not.toBeInTheDocument();
  rerender(renderPage(1, vi.fn(), true));
  await user.click(screen.getByText('Ampliar página'));
  expect(screen.getByAltText(tr('form.review'))).toHaveClass('proof-large');
  expect(container.querySelector('svg.paper')).toBeNull();
});
it('clearing a signature cancels an in-progress image import', async () => {
  const user = userEvent.setup();
  const { container } = render(renderPage());
  await user.click(screen.getByText(tr('form.signature')));
  const clearRect = vi.fn(),
    drawImage = vi.fn(),
    close = vi.fn();
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
    clearRect,
    drawImage,
  } as unknown as CanvasRenderingContext2D);
  const header = new DataView(new ArrayBuffer(24));
  header.setUint32(0, 0x89504e47);
  header.setUint32(16, 90);
  header.setUint32(20, 30);
  const file = { size: 111, type: 'image/png', slice: () => ({ arrayBuffer: async () => header.buffer }) };
  let finish!: (image: unknown) => void;
  const decoding = new Promise((resolve) => {
    finish = resolve;
  });
  const decode = vi.fn(() => decoding);
  vi.stubGlobal('createImageBitmap', decode);
  await act(async () => {
    fireEvent.change(container.querySelector('input[type=file]')!, { target: { files: [file] } });
  });
  expect(decode).toHaveBeenCalledOnce();
  await user.click(screen.getByText(tr('form.erase')));
  await act(async () => {
    finish({ width: 90, height: 30, close });
    await decoding;
  });
  expect(drawImage).not.toHaveBeenCalled();
  expect(close).toHaveBeenCalledOnce();
  expect(screen.getByText(tr('form.insert'))).toBeDisabled();
});
it('does not apply stale profile data after a manual correction', async () => {
  const user = userEvent.setup();
  const apply = vi.fn();
  const key = 'docupilot.profile.example';
  const record = JSON.stringify({ salt: [1], iv: [2], ciphertext: [3] });
  vi.stubGlobal('localStorage', { [key]: record, getItem: (k: string) => (k === key ? record : null) });
  let complete!: (value: Uint8Array) => void;
  const pending = new Promise<Uint8Array>((resolve) => {
    complete = resolve;
  });
  const decrypt = vi.fn(() => pending);
  vi.stubGlobal('crypto', { subtle: { importKey: vi.fn(), deriveKey: vi.fn(), decrypt } });
  const form = (name: string) => <Profile tr={tr} values={{ name }} apply={apply} />;
  const { container, rerender } = render(form(''));
  await user.click(screen.getByText(tr('tool.profile')));
  expect(container.querySelector('datalist option')).toHaveValue('example');
  await user.type(screen.getByLabelText(tr('tool.profileName')), 'example');
  await user.type(screen.getByLabelText(tr('tool.password')), 'example12345');
  await user.click(screen.getByText(tr('tool.unlock')));
  expect(decrypt).toHaveBeenCalledOnce();
  expect(screen.getByText(tr('tool.unlock'))).toBeDisabled();
  rerender(form('Corrected'));
  await act(async () => {
    complete(new TextEncoder().encode('{"name":"Old"}'));
    await pending;
  });
  expect(apply).not.toHaveBeenCalled();
  expect(screen.getByRole('status')).toHaveTextContent('Los datos cambiaron');
  expect(screen.getByLabelText(tr('tool.password'))).toHaveValue('');
});
