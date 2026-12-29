import { useEffect, useRef, useState, type ButtonHTMLAttributes, type ReactNode } from 'react';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { isTauri } from '@tauri-apps/api/core';

export function Button({
  variant = 'primary',
  ...props
}: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: 'primary' | 'secondary' | 'ghost' | 'destructive' }) {
  return <button {...props} className={`button ${variant}`} />;
}
export function IconButton({
  label,
  children,
  ...props
}: ButtonHTMLAttributes<HTMLButtonElement> & { label: string; children: ReactNode }) {
  return (
    <button {...props} className="icon-button" aria-label={label} title={label}>
      {children}
    </button>
  );
}
export function FileDropzone({
  label,
  onSelect,
  onDropPaths,
  children,
}: {
  children?: ReactNode;
  label: string;
  onSelect: () => void;
  onDropPaths?: (paths: string[]) => Promise<void>;
}) {
  const onDropPathsRef = useRef(onDropPaths);
  useEffect(() => {
    onDropPathsRef.current = onDropPaths;
  }, [onDropPaths]);
  useEffect(() => {
    if (!onDropPathsRef.current) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    if (!isTauri()) return;
    try {
      void getCurrentWebview()
        .onDragDropEvent((event) => {
          if (event.payload.type === 'drop' && event.payload.paths.length)
            void onDropPathsRef.current?.(event.payload.paths);
        })
        .then((nextUnlisten) => {
          if (disposed) nextUnlisten();
          else unlisten = nextUnlisten;
        })
        .catch(() => undefined);
    } catch {
      // Browser previews and unavailable native bridges intentionally have no drop listener.
    }
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);
  return (
    <button type="button" className="dropzone" aria-label={label} onClick={onSelect}>
      {children ?? label}
    </button>
  );
}
export function FileCard({
  name,
  mime,
  size,
  children,
}: {
  name: string;
  mime: string;
  size: string;
  children?: ReactNode;
}) {
  return (
    <article className="capability">
      <strong>{name}</strong>
      <span>{mime}</span>
      <span>{size}</span>
      {children}
    </article>
  );
}
export function JobProgress({ value, label }: { value?: number; label: string }) {
  return (
    <progress aria-label={label} value={value} max="1">
      {value ?? 0}
    </progress>
  );
}
export function JobRow({
  name,
  state,
  progress,
  progressLabel,
}: {
  name: string;
  state: string;
  progress?: number;
  progressLabel: string;
}) {
  return (
    <div className="jobs">
      <strong>{name}</strong>
      <span>{state}</span>
      <JobProgress value={progress} label={progressLabel} />
    </div>
  );
}
export function DataTable<T>({
  headers,
  rows,
  getRowKey,
  rowHeight,
  height,
  overscan = 3,
  label,
}: {
  headers: string[];
  rows: T[];
  getRowKey: (row: T) => string;
  rowHeight: number;
  height: number;
  overscan?: number;
  label: string;
}) {
  const [scrollTop, setScrollTop] = useState(0);
  const start = Math.max(0, Math.floor(scrollTop / rowHeight) - overscan);
  const end = Math.min(rows.length, Math.ceil((scrollTop + height) / rowHeight) + overscan);
  return (
    <div
      role="region"
      aria-label={label}
      tabIndex={0}
      style={{ height, overflow: 'auto' }}
      onScroll={(event) => setScrollTop(event.currentTarget.scrollTop)}
    >
      <table>
        <thead>
          <tr>
            {headers.map((header) => (
              <th key={header} scope="col">
                {header}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {start > 0 && (
            <tr aria-hidden="true">
              <td colSpan={headers.length} style={{ height: start * rowHeight }} />
            </tr>
          )}
          {rows.slice(start, end).map((row) => (
            <tr key={getRowKey(row)} style={{ height: rowHeight }}>
              {(row as ReactNode[]).map((cell, cellIndex) => (
                <td key={cellIndex}>{cell}</td>
              ))}
            </tr>
          ))}
          {end < rows.length && (
            <tr aria-hidden="true">
              <td colSpan={headers.length} style={{ height: (rows.length - end) * rowHeight }} />
            </tr>
          )}
        </tbody>
      </table>
    </div>
  );
}
export function SplitDiffViewer({ left, right }: { left: ReactNode; right: ReactNode }) {
  return (
    <div className="split-diff">
      <section>{left}</section>
      <section>{right}</section>
    </div>
  );
}
export function PageThumbnailRail({
  pages,
  onSelect,
  label,
}: {
  pages: number[];
  onSelect: (page: number) => void;
  label: string;
}) {
  return (
    <nav aria-label={label}>
      {pages.map((page) => (
        <button type="button" key={page} onClick={() => onSelect(page)}>
          {page}
        </button>
      ))}
    </nav>
  );
}
export function ConfirmationDialog({
  open,
  title,
  children,
  onConfirm,
  onClose,
  confirmLabel,
  cancelLabel,
}: {
  open: boolean;
  title: string;
  children: ReactNode;
  onConfirm: () => void;
  onClose: () => void;
  confirmLabel: string;
  cancelLabel: string;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);
  const returnFocus = useRef<HTMLElement | null>(null);
  useEffect(() => {
    if (open && typeof ref.current?.showModal === 'function') {
      returnFocus.current = document.activeElement as HTMLElement;
      ref.current.showModal();
      cancelRef.current?.focus();
    } else if (!open && typeof ref.current?.close === 'function') {
      ref.current.close();
      returnFocus.current?.focus();
    }
  }, [open]);
  return (
    <dialog
      ref={ref}
      open={open}
      aria-label={title}
      onClose={onClose}
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
    >
      <h2>{title}</h2>
      {children}
      <Button onClick={onConfirm}>{confirmLabel}</Button>
      <button ref={cancelRef} type="button" className="button secondary" onClick={onClose}>
        {cancelLabel}
      </button>
    </dialog>
  );
}
export function RecoveryDialog(props: Parameters<typeof ConfirmationDialog>[0]) {
  return <ConfirmationDialog {...props} />;
}
export function EmptyState({ children }: { children: ReactNode }) {
  return <div className="empty">{children}</div>;
}
export function DependencyPanel({ name, reason }: { name: string; reason: string }) {
  return (
    <aside className="inline-error">
      <strong>{name}</strong>
      <p>{reason}</p>
    </aside>
  );
}
export function Toast({ children }: { children: ReactNode }) {
  return <div role="status">{children}</div>;
}
export function InlineError({ children }: { children: ReactNode }) {
  return (
    <div role="alert" className="inline-error">
      {children}
    </div>
  );
}
