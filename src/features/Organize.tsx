import { useEffect, useMemo, useState, type ReactNode } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { BatchNames } from './BatchNames';
import { ipc } from '../lib/ipc';
import { useSession } from '../stores/session';
import { tools, size, failure, type Recovery, type Scan, type Tr } from '../lib/tools';
import type { Job } from '../types/domain';

function Results<T>({ items, tr, render }: { items: T[]; tr: Tr; render: (item: T) => ReactNode }) {
  const [page, setPage] = useState(0);
  const total = Math.ceil(items.length / 50);
  const n = Math.min(page, Math.max(total - 1, 0));
  return (
    <>
      {items.slice(n * 50, n * 50 + 50).map(render)}
      {total > 1 && (
        <div className="line">
          <button className="button secondary" disabled={n === 0} onClick={() => setPage(n - 1)}>
            {tr('form.prev')}
          </button>
          <span>
            {n + 1} / {total}
          </span>
          <button className="button secondary" disabled={n + 1 >= total} onClick={() => setPage(n + 1)}>
            {tr('form.next')}
          </button>
        </div>
      )}
    </>
  );
}
export function Cleaner({ tr, refresh, initial = [] }: { tr: Tr; refresh: () => void; initial?: string[] }) {
  const [tab, setTab] = useState<'scan' | 'organize'>('scan');
  return (
    <>
      <div className="switch">
        {(['scan', 'organize'] as const).map((key) => (
          <button key={key} aria-pressed={tab === key} onClick={() => setTab(key)}>
            {tr(`names.${key}`)}
          </button>
        ))}
      </div>
      {tab === 'organize' ? (
        <BatchNames initial={initial} tr={tr} refresh={refresh} />
      ) : (
        <FolderScan tr={tr} refresh={refresh} />
      )}
    </>
  );
}
function FolderScan({ tr, refresh }: { tr: Tr; refresh: () => void }) {
  const { selectedRoot: root, setSelectedRoot: setRoot } = useSession();
  const [scan, setScan] = useState<Scan>(),
    [records, setRecords] = useState<Recovery[]>([]),
    [limit, setLimit] = useState(100),
    [busy, setBusy] = useState(false),
    [error, setError] = useState('');
  const [filter, setFilter] = useState('');
  const [reason, setReason] = useState('');
  const { duplicates, issues, bytes } = useMemo(() => {
    const query = filter.trim().toLocaleLowerCase();
    const contains = (path: string) => path.toLocaleLowerCase().includes(query);
    const duplicates = Object.entries(scan?.duplicates ?? {})
      .filter(([, d]) => contains(d.path) || contains(d.keep))
      .sort(([, a], [, b]) => b.size - a.size || a.path.localeCompare(b.path));
    const issues = (scan?.issues ?? [])
      .filter((i) => (!reason || i.reason === reason) && contains(i.path))
      .sort((a, b) => b.size - a.size || a.path.localeCompare(b.path));
    return { duplicates, issues, bytes: duplicates.reduce((sum, [, d]) => sum + d.size, 0) };
  }, [scan, filter, reason]);
  const [confirm, setConfirm] = useState<{ id: string; folder?: string }>();
  useEffect(() => {
    void tools
      .recoveries()
      .then((rows) => setRecords(rows ?? []))
      .catch((e) => setError(failure(tr, e)));
  }, [tr]);
  const act = async (fn: () => Promise<void>) => {
    setBusy(true);
    setError('');
    setConfirm(undefined);
    try {
      await fn();
      setRecords(await tools.recoveries());
      refresh();
    } catch (e) {
      setError(failure(tr, e));
    } finally {
      setBusy(false);
    }
  };
  const rescan = async () => {
    if (root) setScan(await tools.scan(root, limit));
  };
  const buttons = (id: string, move: boolean) =>
    confirm?.id === id ? (
      <div className="line">
        {confirm.folder && <span>{confirm.folder}</span>}
        <button
          className="button"
          onClick={() =>
            void act(async () => {
              if (move) {
                await tools.move(id);
                await rescan();
              } else {
                await tools.restore(id, confirm.folder);
                setScan(undefined);
              }
            })
          }
        >
          {tr(move ? 'tool.confirm' : 'tool.confirmRestore')}
        </button>
        <button className="button secondary" onClick={() => setConfirm(undefined)}>
          {tr('tool.cancel')}
        </button>
      </div>
    ) : (
      <div className="line">
        <button className="button secondary" onClick={() => setConfirm({ id })}>
          {tr(move ? 'tool.move' : 'tool.restore')}
        </button>
        {!move && (
          <button
            className="button secondary"
            onClick={() =>
              void open({ directory: true, multiple: false })
                .then((folder) => {
                  if (folder) setConfirm({ id, folder });
                })
                .catch((e) => setError(failure(tr, e)))
            }
          >
            {tr('tool.elsewhere')}
          </button>
        )}
      </div>
    );
  return (
    <fieldset className="tool" disabled={busy}>
      <p className="sub">{tr('tool.cleanHelp')}</p>
      <div className="panel">
        <div className="line">
          <button
            className="button secondary"
            onClick={() =>
              void open({ directory: true, multiple: false })
                .then((path) => {
                  if (path) {
                    setFilter('');
                    setReason('');
                    setRoot(path);
                    setScan(undefined);
                    setConfirm(undefined);
                  }
                })
                .catch((e) => setError(failure(tr, e)))
            }
          >
            {tr('home.folder')}
          </button>
          <span>{root}</span>
        </div>
        <div className="line">
          <label>
            {tr('tool.limit')}
            <input type="number" min={1} max={1000000} value={limit} onChange={(e) => setLimit(+e.target.value)} />
          </label>
          <button
            className="button"
            disabled={!root || !Number.isInteger(limit) || limit < 1}
            onClick={() => void act(rescan)}
          >
            {tr('tool.scan')}
          </button>
        </div>
      </div>
      {busy && <p role="status">{tr('tool.working')}</p>}
      {error && (
        <p role="alert" className="inline-error">
          {error}
        </p>
      )}
      {scan && (
        <>
          <div className="panel">
            <h2>
              {scan.count} {tr('tool.files')} · {size(scan.bytes)} · {scan.skipped} {tr('tool.skipped')}
            </h2>
            <div className="line sub">
              {Object.entries(scan.types)
                .sort((a, b) => b[1] - a[1])
                .slice(0, 8)
                .map(([ext, bytes]) => (
                  <span key={ext}>
                    {ext} · {size(bytes)}
                  </span>
                ))}
            </div>
          </div>
          <div className="line">
            <input
              type="search"
              value={filter}
              placeholder={tr('tool.filterName')}
              aria-label={tr('tool.filterName')}
              onChange={(e) => {
                setConfirm(undefined);
                setFilter(e.target.value);
              }}
            />
            {filter && (
              <button
                className="button secondary"
                onClick={() => {
                  setFilter('');
                  setConfirm(undefined);
                }}
              >
                {tr('tool.clearFilter')}
              </button>
            )}
          </div>
          <section className="panel">
            <h2>
              {tr('tool.duplicates')} · {duplicates.length} · {size(bytes)}
            </h2>
            <Results
              key={filter}
              tr={tr}
              items={duplicates}
              render={([id, a]) => (
                <article className="record" key={id}>
                  <strong>
                    {a.path} · {size(a.size)}
                  </strong>
                  <span>
                    {tr('tool.keep')} · {a.keep}
                  </span>
                  <small>SHA-256 · {a.hash}</small>
                  {buttons(id, true)}
                </article>
              )}
            />
          </section>
          <details className="panel">
            <summary>
              {tr('tool.review')} · {issues.length}
            </summary>
            <select value={reason} aria-label={tr('tool.review')} onChange={(e) => setReason(e.target.value)}>
              <option value="">{tr('tool.all')}</option>
              {(['large', 'old', 'empty'] as const).map((r) => (
                <option value={r} key={r}>
                  {tr(`tool.${r}`)}
                </option>
              ))}
            </select>
            <Results
              key={filter + reason}
              tr={tr}
              items={issues}
              render={(item) => (
                <p key={item.path}>
                  {tr(`tool.${item.reason}`)} · {item.path} · {size(item.size)}
                </p>
              )}
            />
          </details>
        </>
      )}
      <section className="panel">
        <h2>
          {tr('tool.recover')} · {records.length}
        </h2>
        {records.map((r) => (
          <article className="record" key={r.id}>
            <strong>
              {r.path} · {size(r.size)}
            </strong>
            <span>{new Date(r.date).toLocaleString()}</span>
            {buttons(r.id, false)}
          </article>
        ))}
      </section>
    </fieldset>
  );
}
export function History({ jobs, tr, refresh }: { jobs: Job[]; tr: Tr; refresh: () => void }) {
  const [q, setQ] = useState(''),
    [state, setState] = useState(''),
    [error, setError] = useState('');
  const filtered = jobs.filter(
    (j) => (!state || j.state === state) && (j.kind + ' ' + j.createdAt).toLowerCase().includes(q.toLowerCase()),
  );
  return (
    <>
      <p className="sub">{tr('tool.historyHelp')}</p>
      <div className="line">
        <input
          aria-label={tr('tool.search')}
          placeholder={tr('tool.search')}
          value={q}
          onChange={(e) => setQ(e.target.value)}
        />
        <select aria-label={tr('tool.all')} value={state} onChange={(e) => setState(e.target.value)}>
          <option value="">{tr('tool.all')}</option>
          {Array.from(new Set(jobs.map((j) => j.state))).map((s) => (
            <option key={s} value={s}>
              {tr(`status.${s}`)}
            </option>
          ))}
        </select>
      </div>
      {error && <p role="alert">{error}</p>}
      <section className="panel">
        {!filtered.length && <p>{tr('tool.none')}</p>}
        {filtered.map((j) => (
          <article className="record" key={j.id}>
            <div className="spread">
              <strong>{j.kind === 'organize' ? tr('names.organize') : j.kind}</strong>
              <span>{tr(`status.${j.state}`)}</span>
            </div>
            <div className="spread">
              <span className="sub">
                {new Date(j.createdAt).toLocaleString()} {j.error?.code}
              </span>
              <div className="line">
                {j.state === 'completed' &&
                  !['read', 'compare', 'fields', 'clean', 'speak', 'organize'].includes(j.kind) && (
                    <button
                      className="button secondary"
                      onClick={() => void tools.show(j.id).catch((e) => setError(failure(tr, e)))}
                    >
                      {tr('home.output')}
                    </button>
                  )}
                {j.retryAvailable && ['completed', 'failed', 'cancelled'].includes(j.state) && (
                  <button
                    className="button secondary"
                    onClick={() =>
                      void ipc
                        .retryJob(j.id)
                        .then(refresh)
                        .catch((e) => {
                          setError(failure(tr, e));
                          refresh();
                        })
                    }
                  >
                    {tr('queue.retry')}
                  </button>
                )}
                {(j.kind !== 'organize' || j.state === 'rolled_back') &&
                  ['completed', 'failed', 'cancelled', 'rolled_back'].includes(j.state) && (
                    <button
                      className="icon-button"
                      onClick={() =>
                        void tools
                          .forget(j.id)
                          .then(() => {
                            setError('');
                            refresh();
                          })
                          .catch((e) => setError(failure(tr, e)))
                      }
                    >
                      {tr('tool.forget')}
                    </button>
                  )}
              </div>
            </div>
          </article>
        ))}
      </section>
    </>
  );
}
