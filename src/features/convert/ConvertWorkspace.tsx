import { useEffect, useRef, useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { isTauri } from '@tauri-apps/api/core';
import { FileCard } from '../../components/primitives';
import { isExecutableRoute, routeExecutionStatus } from '../../app/availability';
import { t } from '../../i18n';
import { ipc, IpcError } from '../../lib/ipc';
import type { Adapter, Capability, FileAsset, Job, Settings } from '../../types/domain';
type Translate = (key: Parameters<typeof t>[1]) => string;
export function ConvertWorkspace({
  tr,
  capabilities,
  adapters,
  settings,
  onJob,
  onRoute,
}: {
  onRoute?: (id: string) => void;
  tr: Translate;
  capabilities: Capability[];
  adapters: Adapter[];
  settings: Settings | null;
  onJob: (job: Job) => void;
}) {
  const [asset, setAsset] = useState<FileAsset | null>(null),
    [destination, setDestination] = useState(settings?.outputDirectory ?? ''),
    [backup, setBackup] = useState(false),
    [confirmed, setConfirmed] = useState(false),
    [job, setJob] = useState<Job | null>(null),
    [error, setError] = useState<string | null>(null),
    [query, setQuery] = useState(''),
    [filter, setFilter] = useState<'all' | 'ready' | 'unavailable'>('all');
  const jobPoll = useRef({ generation: 0, inFlight: false, jobId: null as string | null });
  const onJobRef = useRef(onJob);
  onJobRef.current = onJob;
  const jobId = job?.id;
  const jobState = job?.state;
  useEffect(() => {
    if (!jobId || !jobState || ['completed', 'failed', 'cancelled', 'rolled_back'].includes(jobState)) return;
    let disposed = false;
    const polling = jobPoll.current;
    const generation = ++polling.generation;
    polling.jobId = jobId;
    const refresh = () => {
      if (polling.inFlight) return;
      polling.inFlight = true;
      void ipc
        .getJob(jobId)
        .then((next) => {
          if (!disposed && polling.generation === generation && polling.jobId === jobId) {
            setJob(next);
            onJobRef.current(next);
          }
        })
        .catch(() => {})
        .finally(() => {
          polling.inFlight = false;
        });
    };
    const id = window.setInterval(refresh, 1000);
    return () => {
      disposed = true;
      if (polling.generation === generation) {
        polling.generation += 1;
        polling.jobId = null;
      }
      window.clearInterval(id);
    };
  }, [jobId, jobState, onJob]);
  const pick = async () => {
    if (!isTauri()) {
      setError(tr('error.ipc'));
      return;
    }
    let selected: string | null;
    try {
      selected = (await open({ multiple: false, directory: false })) as string | null;
    } catch {
      setError(tr('error.ipc'));
      return;
    }
    if (typeof selected === 'string') {
      try {
        const [next] = await ipc.analyzePaths([selected]);
        if (next?.extension === 'txt') setAsset(next);
        else setError(tr('convert.txtOnly'));
      } catch {
        setError(tr('error.ipc'));
      }
    }
  };
  const start = async () => {
    if (!asset || !destination || (backup && !confirmed)) return;
    try {
      const next = await ipc.createConversionJob({
        asset,
        outputDirectory: destination,
        collision: backup ? 'replace_with_confirmed_backup' : 'fail',
        options: { preserveBlankLines: true, lineBreakMode: 'paragraph' },
      });
      setJob(next);
      onJob(next);
      setError(null);
    } catch (cause) {
      setError(cause instanceof IpcError ? cause.domain.safeMessage : tr('error.ipc'));
    }
  };
  const routes = capabilities.filter((route) => {
    const status = routeExecutionStatus(route.id, adapters);
    return (
      (filter === 'all' || filter === status) &&
      `${route.id} ${tr(route.displayNameKey as Parameters<typeof t>[1])}`.toLowerCase().includes(query.toLowerCase())
    );
  });
  return (
    <>
      <section aria-labelledby="route-explorer-title">
        <div className="section-heading">
          <div>
            <p className="eyebrow">
              {capabilities.length} {tr('convert.routeCount')}
            </p>
            <h2 id="route-explorer-title">{tr('capabilities.title')}</h2>
          </div>
        </div>
        <div className="route-controls">
          <label>
            <span>{tr('convert.searchRoutes')}</span>
            <input
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder={tr('convert.searchPlaceholder')}
            />
          </label>
          <label>
            <span>{tr('convert.filterStatus')}</span>
            <select value={filter} onChange={(event) => setFilter(event.target.value as typeof filter)}>
              <option value="all">{tr('convert.filterAll')}</option>
              <option value="ready">{tr('convert.filterReady')}</option>
              <option value="unavailable">{tr('convert.filterUnavailable')}</option>
            </select>
          </label>
        </div>
        <div className="capability-grid route-grid">
          {routes.map((c) => {
            const executable = isExecutableRoute(c.id, adapters);
            const diagnostic = adapters.find((adapter) => adapter.id === c.adapterId);
            return (
              <article className="capability" key={c.id}>
                <strong>{tr(c.displayNameKey as Parameters<typeof t>[1])}</strong>
                <span className="route-id">{c.id}</span>
                <span className="status-marker" data-status={routeExecutionStatus(c.id, adapters)}>
                  {executable ? tr('convert.ready') : tr('convert.unavailable')}
                </span>
                {executable && onRoute && (
                  <button type="button" className="button secondary" onClick={() => onRoute(c.id)}>
                    {tr('nav.convert')}
                  </button>
                )}
                {!executable && (
                  <button disabled aria-describedby="route-unavailable" type="button">
                    {tr('convert.unavailable')}
                  </button>
                )}
                {diagnostic && (
                  <span className="diagnostic">
                    {tr('convert.adapterDiagnostic')}:{' '}
                    {diagnostic.status === 'available'
                      ? tr('capabilities.available')
                      : diagnostic.status === 'error'
                        ? tr('capabilities.error')
                        : tr('capabilities.required')}
                  </span>
                )}
              </article>
            );
          })}
        </div>
        {!routes.length && <p role="status">{tr('convert.noRoutes')}</p>}
        <p id="route-unavailable" hidden>
          {tr('section.notExecutable')}
        </p>
      </section>
      {(!onRoute || navigator.userAgent.includes('Windows')) && (
        <section className="conversion-workbench" aria-labelledby="txt-conversion-title">
          <p className="eyebrow">{tr('convert.ready')}</p>
          <h2 id="txt-conversion-title">{tr('convert.txtTitle')}</h2>
          <button className="button" type="button" onClick={() => void pick()}>
            {tr('convert.chooseTxt')}
          </button>
          {asset && (
            <FileCard name={asset.name} mime={asset.detectedMime} size={String(asset.size)}>
              <span>{asset.hash}</span>
            </FileCard>
          )}
          <label>
            {tr('convert.destination')}
            <input value={destination} onChange={(e) => setDestination(e.target.value)} />
          </label>
          <label>
            <input
              type="checkbox"
              checked={backup}
              onChange={(e) => {
                setBackup(e.target.checked);
                setConfirmed(false);
              }}
            />
            {tr('convert.backup')}
          </label>
          {backup && (
            <label>
              <input type="checkbox" checked={confirmed} onChange={(e) => setConfirmed(e.target.checked)} />
              {tr('convert.confirm')}
            </label>
          )}
          <button
            className="button"
            type="button"
            disabled={!asset || !destination || (backup && !confirmed)}
            onClick={() => void start()}
          >
            {tr('convert.start')}
          </button>
          {job && (
            <section aria-live="polite">
              <p>{tr(`status.${job.state}` as Parameters<typeof t>[1])}</p>
              <progress value={job.progress ?? 0} max="1" />
              {job.state === 'completed' && (
                <button
                  className="button secondary"
                  type="button"
                  onClick={() => void ipc.openJobOutputDirectory(job.id).catch(() => setError(tr('error.ipc')))}
                >
                  {tr('convert.openOutput')}
                </button>
              )}
              {['queued', 'preparing', 'running', 'paused'].includes(job.state) && (
                <button
                  className="button secondary"
                  onClick={() =>
                    void ipc
                      .cancelJob(job.id)
                      .then((next) => {
                        setJob(next);
                        onJob(next);
                      })
                      .catch((cause) =>
                        setError(cause instanceof IpcError ? cause.domain.safeMessage : tr('error.ipc')),
                      )
                  }
                >
                  {tr('convert.cancel')}
                </button>
              )}
            </section>
          )}
          {error && (
            <div role="alert" className="inline-error">
              {error}
            </div>
          )}
        </section>
      )}
    </>
  );
}
