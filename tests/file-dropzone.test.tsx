import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, expect, it, vi } from 'vitest';
const m = vi.hoisted(() => ({
  tauri: false,
  current: vi.fn(),
  register: vi.fn(),
  unlisten: vi.fn(),
  handler: undefined as ((event: { payload: { type: string; paths: string[] } }) => void) | undefined,
}));
vi.mock('@tauri-apps/api/core', () => ({ isTauri: () => m.tauri }));
vi.mock('@tauri-apps/api/webview', () => ({ getCurrentWebview: m.current }));
import { FileDropzone } from '../src/components/primitives';
beforeEach(() => {
  m.tauri = false;
  m.current.mockReset();
  m.register.mockReset();
  m.unlisten.mockReset();
  m.handler = undefined;
});
it('guards browser registration while preserving click', async () => {
  const click = vi.fn();
  render(<FileDropzone label="Files" onSelect={click} onDropPaths={vi.fn()} />);
  await userEvent.click(screen.getByRole('button', { name: 'Files' }));
  expect(click).toHaveBeenCalledOnce();
  expect(m.current).not.toHaveBeenCalled();
});
it('swallows synchronous native registration failures', () => {
  m.tauri = true;
  m.current.mockImplementation(() => {
    throw new Error('bridge');
  });
  expect(() => render(<FileDropzone label="Files" onSelect={vi.fn()} onDropPaths={vi.fn()} />)).not.toThrow();
});
it('swallows asynchronous native registration failures', async () => {
  m.tauri = true;
  m.current.mockReturnValue({ onDragDropEvent: () => Promise.reject(new Error('bridge')) });
  render(<FileDropzone label="Files" onSelect={vi.fn()} onDropPaths={vi.fn()} />);
  await Promise.resolve();
  expect(screen.getByRole('button', { name: 'Files' })).toBeInTheDocument();
});
it('handles drops and cleans late listeners', async () => {
  m.tauri = true;
  let resolve!: (value: () => void) => void;
  m.current.mockReturnValue({
    onDragDropEvent: (handler: typeof m.handler) => {
      m.handler = handler;
      return new Promise((nextResolve) => {
        resolve = nextResolve;
      });
    },
  });
  const drop = vi.fn();
  const view = render(<FileDropzone label="Files" onSelect={vi.fn()} onDropPaths={drop} />);
  await waitFor(() => expect(resolve).toBeTypeOf('function'));
  m.handler?.({ payload: { type: 'drop', paths: ['a'] } });
  expect(drop).toHaveBeenCalledWith(['a']);
  view.unmount();
  resolve(m.unlisten);
  await Promise.resolve();
  expect(m.unlisten).toHaveBeenCalledOnce();
});
