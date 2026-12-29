import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from 'react';
import { ArrowUp, ArrowDown, Search } from 'lucide-react';
import type { Tr } from '../lib/tools';
import { useEditorLabels } from './editorLabels';

function nextHit(hits: number[], cursor: number) {
  let start = 0,
    end = hits.length;
  while (start < end) {
    const mid = (start + end) >>> 1;
    if (hits[mid] < cursor) start = mid + 1;
    else end = mid;
  }
  return start;
}

export function ReaderSearch({
  editor,
  active,
  tr,
  text,
}: {
  editor: RefObject<HTMLTextAreaElement>;
  active: boolean;
  tr: Tr;
  text: string;
}) {
  const labels = useEditorLabels();
  const input = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState('');
  const [exact, setExact] = useState(false);
  const [position, setPosition] = useState<number>();
  const hits = useMemo(() => {
    const indices: number[] = [];
    if (query) {
      const pattern = new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), exact ? 'gu' : 'giu');
      for (const match of text.matchAll(pattern)) indices.push(match.index);
    }
    return indices;
  }, [text, query, exact]);
  useEffect(() => setPosition(undefined), [hits]);
  const find = useCallback(
    (back = false) => {
      const area = editor.current;
      if (!area || !hits.length || area.matches(':disabled')) return;
      const i = nextHit(hits, back ? area.selectionStart : area.selectionEnd);
      const index = (i + (back ? hits.length - 1 : 0)) % hits.length;
      const pos = hits[index];
      area.focus();
      area.setSelectionRange(pos, pos + query.length);
      setPosition(index + 1);
    },
    [editor, hits, query],
  );
  useEffect(() => {
    if (!active) return;
    const focus = (e: KeyboardEvent) => {
      if (e.isComposing || document.querySelector('[role="dialog"]')) return;
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') {
        e.preventDefault();
        input.current?.focus();
        input.current?.select();
      } else if (e.key === 'F3' && query) {
        e.preventDefault();
        find(e.shiftKey);
      }
    };
    window.addEventListener('keydown', focus);
    return () => window.removeEventListener('keydown', focus);
  }, [active, find, query]);
  return (
    <div className="line">
      <Search size={18} aria-hidden="true" />
      <input
        type="search"
        ref={input}
        placeholder={tr('tool.findText') + ' · Ctrl+F'}
        aria-label={tr('tool.findText')}
        maxLength={500}
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return;
          if (e.key === 'Enter') {
            e.preventDefault();
            find(e.shiftKey);
          }
          if (e.key === 'Escape') {
            e.preventDefault();
            setQuery('');
            editor.current?.focus();
          }
        }}
      />
      <button
        className="icon-button"
        aria-label={labels.caseSensitive}
        title={labels.caseSensitive}
        aria-pressed={exact}
        onClick={() => setExact(!exact)}
      >
        <span style={{ fontWeight: exact ? 800 : 400, textDecoration: exact ? 'underline' : 'none' }}>Aa</span>
      </button>
      <button
        className="icon-button"
        aria-label={tr('tool.previousMatch')}
        title={tr('tool.previousMatch') + ' · Shift+F3'}
        disabled={!hits.length}
        onClick={() => find(true)}
      >
        <ArrowUp size={18} />
      </button>
      <button
        className="icon-button"
        aria-label={tr('tool.nextMatch')}
        title={tr('tool.nextMatch') + ' · F3'}
        disabled={!hits.length}
        onClick={() => find()}
      >
        <ArrowDown size={18} />
      </button>
      {query && (
        <span className="sub" role="status">
          {hits.length
            ? labels.matches + ' · ' + (position ? position + ' / ' : '') + hits.length
            : tr('tool.noMatches')}
        </span>
      )}
    </div>
  );
}
