import { useState, useEffect } from 'react';
import { ArrowRight, Files, Undo2, FolderTree, Check } from 'lucide-react';
import { open } from '@tauri-apps/plugin-dialog';
import { FileDropzone } from '../components/primitives';
import { call } from '../lib/ipc';
import { failure, size, type Tr } from '../lib/tools';

interface Row {
  source: string;
  destination: string;
  size: number;
  conflict?: boolean;
}
interface Preview {
  token: string | null;
  rows: Row[];
  changes: number;
}
interface Batch {
  id: string;
  date: string;
  phase: string;
  rows: Row[];
}
const tokens = ['name', 'counter', 'date', 'year', 'month', 'type', 'ext'];
const folders = ['none', 'type', 'ext', 'year', 'month'] as const;
const listBatches = () => call<Batch[]>('name_batches');

function ChangeList({ rows, reverse, tr }: { rows: Row[]; reverse?: boolean; tr: Tr }) {
  return (
    <ol className="name-list">
      {rows.map(({ source, destination, size: bytes, conflict }) => (
        <li key={source}>
          <span>{reverse ? destination : source}</span>
          <ArrowRight size={16} aria-hidden="true" />
          <strong>{reverse ? source : destination}</strong>
          <small>
            {conflict ? tr('names.conflict') : source === destination ? tr('names.unchanged') : size(bytes)}
          </small>
        </li>
      ))}
    </ol>
  );
}

export function BatchNames({ tr, refresh, initial }: { tr: Tr; refresh: () => void; initial: string[] }) {
  const [files, setFiles] = useState(initial);
  const [pattern, setPattern] = useState('{name}');
  const [group, setGroup] = useState('type');
  const [preview, setPreview] = useState<Preview>();
  const [batches, setBatches] = useState<Batch[]>([]);
  const [confirm, setConfirm] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [message, setMessage] = useState('');
  useEffect(() => {
    let current = true;
    listBatches()
      .then((rows) => {
        if (current) setBatches(rows ?? []);
      })
      .catch((e) => {
        if (current) setError(failure(tr, e));
      });
    return () => {
      current = false;
    };
  }, [tr]);
  const reset = () => {
    setPreview(undefined);
    setConfirm('');
    setError('');
    setMessage('');
  };
  const choose = (paths: string[]) => {
    if (busy || !paths.length) return;
    reset();
    setFiles([...new Set(paths)]);
  };
  const act = async (action: () => Promise<void>, changed = false) => {
    setBusy(true);
    setError('');
    setMessage('');
    setConfirm('');
    try {
      await action();
    } catch (e) {
      setError(failure(tr, e));
    } finally {
      if (changed) {
        setPreview(undefined);
        refresh();
        try {
          setBatches(await listBatches());
        } catch (e) {
          setError(failure(tr, e));
        }
      }
      setBusy(false);
    }
  };
  const confirmAction = (token: string, label: string, run: () => Promise<void>) =>
    confirm === token ? (
      <div className="line">
        <strong>{tr('names.confirm')}</strong>
        <button className="button" onClick={() => void act(run, true)}>
          <Check size={16} />
          {label}
        </button>
        <button className="button secondary" onClick={() => setConfirm('')}>
          {tr('tool.cancel')}
        </button>
      </div>
    ) : (
      <button className="button secondary" onClick={() => setConfirm(token)}>
        {label}
      </button>
    );
  return (
    <fieldset className="tool" disabled={busy}>
      <p className="sub">{tr('names.help')}</p>
      <FileDropzone
        label={tr('tool.transfer')}
        onDropPaths={async (paths) => choose(paths)}
        onSelect={() =>
          void open({ multiple: true, directory: false })
            .then((result) => {
              if (result) choose(Array.isArray(result) ? result : [result]);
            })
            .catch((e) => setError(failure(tr, e)))
        }
      >
        <Files size={20} />
        {tr('tool.transfer')}
      </FileDropzone>
      {files.length > 0 && (
        <section className="panel">
          <div className="spread">
            <h2>
              {files.length} {tr('tool.files')}
            </h2>
            <button
              className="button secondary"
              onClick={() => {
                reset();
                setFiles([]);
              }}
            >
              {tr('tool.clear')}
            </button>
          </div>
          <details>
            <summary>{tr('names.selection')}</summary>
            <ul className="name-list">
              {files.map((path) => (
                <li key={path} className="spread">
                  <span>{path}</span>
                  <button
                    className="button secondary"
                    onClick={() => {
                      reset();
                      setFiles(files.filter((p) => p !== path));
                    }}
                  >
                    {tr('names.exclude')}
                  </button>
                </li>
              ))}
            </ul>
          </details>
          <div className="line">
            <label>
              {tr('names.pattern')}
              <input
                value={pattern}
                maxLength={200}
                onChange={(e) => {
                  reset();
                  setPattern(e.target.value);
                }}
              />
            </label>
            <label>
              {tr('names.folder')}
              <select
                value={group}
                onChange={(e) => {
                  reset();
                  setGroup(e.target.value);
                }}
              >
                {folders.map((f) => (
                  <option key={f} value={f}>
                    {tr(`names.${f}`)}
                  </option>
                ))}
              </select>
            </label>
          </div>
          <div className="line tokens">
            {tokens.map((key) => (
              <button
                key={key}
                onClick={() => {
                  reset();
                  setPattern(pattern + '{' + key + '}');
                }}
              >
                {'{' + key + '}'}
              </button>
            ))}
          </div>
          <p className="sub">{tr('names.variables')}</p>
          <button
            className="button"
            disabled={busy || files.length > 500 || !pattern.trim() || pattern.length > 200}
            onClick={() =>
              void act(async () => {
                setPreview(undefined);
                setPreview(await call<Preview>('preview_names', { paths: files, pattern, group }));
              })
            }
          >
            <FolderTree size={17} />
            {tr('names.preview')}
          </button>
          {files.length > 500 && <p role="alert">{tr('names.limit')}</p>}
        </section>
      )}
      {preview && (
        <section className="panel">
          <h2>
            {tr('names.changes')} · {preview.changes}
          </h2>
          <ChangeList rows={preview.rows} tr={tr} />
          {preview.token ? (
            confirmAction(preview.token, tr('names.apply'), async () => {
              await call('apply_names', { token: preview.token });
              setFiles([]);
              setMessage(tr('names.done'));
            })
          ) : (
            <p role="alert">{tr(preview.rows.some((r) => r.conflict) ? 'names.blocked' : 'names.nothing')}</p>
          )}
        </section>
      )}
      {busy && <p role="status">{tr('tool.working')}</p>}
      {message && <p role="status">{message}</p>}
      {error && (
        <p role="alert" className="inline-error">
          {error}
        </p>
      )}
      <section className="panel">
        <h2>
          <Undo2 size={17} aria-hidden="true" /> {tr('names.previous')} · {batches.length}
        </h2>
        {!batches.length && <p className="sub">{tr('names.empty')}</p>}
        {batches.map((b) => (
          <details key={b.id}>
            <summary>
              {new Date(b.date).toLocaleString()} · {b.rows.length} {tr('tool.files')} ·{' '}
              {tr(b.phase === 'applied' ? 'names.undo' : 'names.recover')}
            </summary>
            {b.phase !== 'applied' && <p role="alert">{tr('tool.BATCH_RECOVERY')}</p>}
            <ChangeList rows={b.rows} reverse tr={tr} />
            {confirmAction(b.id, tr('names.undo'), async () => {
              await call('undo_names', { id: b.id });
              setMessage(tr('names.restored'));
              setFiles([]);
            })}
          </details>
        ))}
      </section>
    </fieldset>
  );
}
