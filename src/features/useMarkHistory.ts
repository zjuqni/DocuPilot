import { useState } from 'react';

export interface Mark {
  kind: 'signature' | 'text';
  page: number;
  x: number;
  y: number;
  width: number;
  height: number;
  value: string;
}

interface Frame {
  page: number;
  marks: Mark[];
}

interface History {
  marks: Mark[];
  past: Frame[];
  future: Frame[];
  group?: symbol;
}

const append = (frames: Frame[], frame: Frame) => [...frames.slice(-29), frame];

// Only restore marks on the visible page. Full strokes and text edits are single
// operations, and frames share the underlying marks (including PNG strings).
export function useMarkHistory(page: number) {
  const [{ marks, past, future, group }, setHistory] = useState<History>({ marks: [], past: [], future: [] });
  const current = { page, marks: marks.filter((m) => m.page === page) };
  const replace = (updated: Mark[], edit?: symbol) => {
    setHistory({
      marks: updated,
      past: edit && group === edit ? past : append(past, current),
      future: future.filter((frame) => frame.page !== page),
      group: edit,
    });
  };
  const restore = (undo: boolean) => {
    const frames = undo ? past : future;
    const frame = [...frames].reverse().find((f) => f.page === page);
    if (!frame || marks.length - current.marks.length + frame.marks.length > 100) return;
    return () => {
      const rest = frames.filter((f) => f !== frame);
      setHistory({
        marks: [...marks.filter((m) => m.page !== page), ...frame.marks],
        past: undo ? rest : append(past, current),
        future: undo ? append(future, current) : rest,
      });
    };
  };
  return { marks, replace, undo: restore(true), redo: restore(false) };
}
