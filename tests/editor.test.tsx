import { createRef } from 'react';
import { fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { it, expect, vi, afterEach } from 'vitest';
import { ReaderSearch } from '../src/features/ReaderSearch';
import { FormEditor } from '../src/features/FormEditor';
import { Cleaner } from '../src/features/Organize';
import { useSession } from '../src/stores/session';
import { tools, type Tr, type Result } from '../src/lib/tools';
import { t } from '../src/i18n';

const tr: Tr = (k) => t('es', k);
afterEach(() => {
  vi.restoreAllMocks();
});
it('finds literal punctuation in both directions, wraps and focuses with Ctrl+F', async () => {
  const editor = createRef<HTMLTextAreaElement>();
  const text = 'A.B / a.b / axb';
  render(
    <>
      <ReaderSearch active editor={editor} tr={tr} text={text} />
      <textarea ref={editor} defaultValue={text} />
    </>,
  );
  const user = userEvent.setup();
  await user.keyboard('{Control>}f{/Control}');
  const search = screen.getByRole('searchbox');
  expect(search).toHaveFocus();
  await user.type(search, 'a.b{Enter}');
  expect(editor.current?.selectionStart).toBe(0);
  await user.click(screen.getByLabelText(tr('tool.nextMatch')));
  expect(editor.current?.selectionStart).toBe(6);
  await user.click(screen.getByLabelText(tr('tool.nextMatch')));
  expect(editor.current?.selectionStart).toBe(0);
  await user.click(screen.getByLabelText(tr('tool.previousMatch')));
  expect(editor.current?.selectionStart).toBe(6);
});
it('previews and exports only explicitly placed marks, retaining edits when changing pages', async () => {
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
    measureText: () => ({ width: 300 }),
  } as unknown as CanvasRenderingContext2D);
  const user = userEvent.setup();
  const run = vi.fn().mockResolvedValue(undefined);
  const show = (page: number, proof = false) => (
    <FormEditor
      tr={tr}
      data={{
        job: { id: 'editor' } as Result['job'],
        fields: [],
        formPage: page,
        preview: 'AA==',
        pageCount: 2,
        proof,
      }}
      valid
      run={run}
    />
  );
  const { rerender } = render(show(1));
  const save = screen.getByText(tr('tool.fill'));
  expect(save).toBeDisabled();
  await user.click(screen.getByText(tr('form.addText')));
  expect(save).toBeDisabled();
  await user.type(screen.getByLabelText(tr('form.content')), 'Sol');
  await user.click(screen.getByLabelText(tr('form.next')));
  expect(run).toHaveBeenCalledWith('fields', expect.objectContaining({ formPage: 2, marks: [] }));
  rerender(show(2));
  await user.click(screen.getByText(tr('form.review')));
  const marks = [expect.objectContaining({ kind: 'text', page: 1, value: 'Sol' })];
  expect(run).toHaveBeenLastCalledWith('fields', expect.objectContaining({ proof: true, marks }));
  rerender(show(2, true));
  expect(screen.queryByText(tr('form.signature'))).not.toBeInTheDocument();
  await user.click(screen.getByText(tr('tool.fill')));
  expect(run).toHaveBeenLastCalledWith('fill', { marks });
});
it('can reach every duplicate and review item without triggering a move', async () => {
  useSession.setState({ selectedRoot: '/test' });
  vi.spyOn(tools, 'recoveries').mockResolvedValue([]);
  const move = vi.spyOn(tools, 'move');
  const rows = Array.from({ length: 245 }, (_, i) => ({
    path: '/test/file-' + i,
    size: i,
    keep: '/test/keep',
    hash: 'aa',
    reason: 'old' as const,
  }));
  vi.spyOn(tools, 'scan').mockResolvedValue({
    count: 245,
    bytes: 1,
    skipped: 0,
    types: {},
    issues: rows,
    duplicates: Object.fromEntries(rows.map((r, i) => [String(i), r])),
  });
  const user = userEvent.setup();
  render(<Cleaner tr={tr} refresh={vi.fn()} />);
  await user.click(screen.getByText(tr('tool.scan')));
  expect(await screen.findAllByText('/test/file-244', { exact: false })).toHaveLength(2);
  expect(screen.queryByText('/test/file-0 ·', { exact: false })).not.toBeInTheDocument();
  fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'File-0' } });
  expect(screen.getAllByText('/test/file-0 ·', { exact: false })).toHaveLength(2);
  expect(move).not.toHaveBeenCalled();
});
