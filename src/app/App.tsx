import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { isTauri } from '@tauri-apps/api/core';
import {
  BookOpen,
  ClipboardPenLine,
  Clock3,
  Cog,
  FileText,
  Home as HomeIcon,
  Menu,
  Scissors,
  Shuffle,
  X,
  type LucideIcon,
} from 'lucide-react';
import { open } from '@tauri-apps/plugin-dialog';
import { isExecutableSection } from './availability';
import { ipc, IpcError } from '../lib/ipc';
import { HomeWorkspace } from '../features/home/HomeWorkspace';
import { SettingsWorkspace } from '../features/settings/SettingsWorkspace';
import { DocumentTools } from '../features/DocumentTools';
import { Cleaner, History } from '../features/Organize';
import { tools, type Tool } from '../lib/tools';
import { ListTodo, Files } from 'lucide-react';
import { t } from '../i18n';
import { useSession, type Section } from '../stores/session';
import type { Adapter, Capability, DomainError, FileAsset, Job, Settings } from '../types/domain';

const navigation: { id: Section; icon: LucideIcon }[] = [
  { id: 'home', icon: HomeIcon },
  { id: 'convert', icon: Shuffle },
  { id: 'forms', icon: ClipboardPenLine },
  { id: 'clean', icon: Scissors },
  { id: 'read', icon: BookOpen },
  { id: 'compare', icon: FileText },
  { id: 'history', icon: Clock3 },
  { id: 'settings', icon: Cog },
];
const labels: Record<Section, Parameters<typeof t>[1]> = {
  home: 'nav.home',
  convert: 'nav.convert',
  forms: 'nav.forms',
  clean: 'nav.clean',
  read: 'nav.read',
  compare: 'nav.compare',
  history: 'nav.history',
  settings: 'nav.settings',
};

export function App() {
  const session = useSession();
  const { locale, sidebarCollapsed, queueOpen, section, setLocale, setQueueOpen, setSelectedRoot, toggleSidebar } =
    session;
  const [capabilities, setCapabilities] = useState<Capability[]>([]);
  const [adapters, setAdapters] = useState<Adapter[]>([]);
  const [jobs, setJobs] = useState<Job[]>([]);
  const [assets, setAssets] = useState<FileAsset[]>([]);
  const [analysisCount, setAnalysisCount] = useState<number | null>(null);
  const [settings, setSettings] = useState<Settings | null>(null);
  const [error, setError] = useState<DomainError | null>(null);
  const [systemDark, setSystemDark] = useState(
    () => window.matchMedia?.('(prefers-color-scheme: dark)').matches ?? true,
  );
  const appSurface = useRef<HTMLDivElement>(null);
  const queueTrigger = useRef<HTMLButtonElement>(null);
  const queueOpener = useRef<HTMLButtonElement | null>(null);
  const queueRestoreFrame = useRef<number | null>(null);
  const jobRequestSequence = useRef(0);
  const queuePoll = useRef({ active: false, generation: 0, inFlight: false, pending: false });
  const tr = useCallback((key: Parameters<typeof t>[1]) => t(locale, key), [locale]);
  const [visited, setVisited] = useState<Tool[]>([]);
  const refresh = useCallback(() => {
    void ipc
      .listJobs()
      .then(setJobs)
      .catch(() => setError({ code: 'IPC_FAILURE', messageKey: 'error.ipc', safeMessage: '' }));
  }, []);
  const onJob = useCallback(
    (job: Job) => setJobs((current) => [job, ...current.filter((item) => item.id !== job.id)]),
    [],
  );
  const activeSection = isExecutableSection(section) ? section : 'home';

  useLayoutEffect(() => {
    document.documentElement.lang = locale;
  }, [locale]);

  useEffect(() => {
    const requestSequence = ++jobRequestSequence.current;
    Promise.all([ipc.listCapabilities(), ipc.detectAdapters(), ipc.listJobs(), ipc.getSettings()])
      .then(([caps, nextAdapters, nextJobs, nextSettings]) => {
        setCapabilities(caps);
        setAdapters(nextAdapters);
        if (requestSequence === jobRequestSequence.current) setJobs(nextJobs);
        setSettings(nextSettings);
        setLocale(nextSettings.language);
      })
      .catch((cause: unknown) =>
        setError(
          cause instanceof IpcError
            ? cause.domain
            : { code: 'IPC_FAILURE', messageKey: 'error.ipc', safeMessage: 'Local IPC failed.' },
        ),
      );
  }, [setLocale]);
  const refreshQueue = useCallback(async () => {
    const polling = queuePoll.current;
    if (!polling.active) return;
    if (polling.inFlight) {
      polling.pending = true;
      return;
    }
    polling.inFlight = true;
    const generation = polling.generation;
    const requestSequence = ++jobRequestSequence.current;
    try {
      const next = await ipc.listJobs();
      if (polling.active && polling.generation === generation && requestSequence === jobRequestSequence.current)
        setJobs(next);
    } catch {
      /* Retain the last confirmed queue state. */
    } finally {
      polling.inFlight = false;
      if (polling.active && polling.pending) {
        polling.pending = false;
        void refreshQueue();
      }
    }
  }, []);
  useEffect(() => {
    const polling = queuePoll.current;
    if (!queueOpen) {
      polling.active = false;
      polling.pending = false;
      polling.generation += 1;
      return;
    }
    polling.active = true;
    polling.generation += 1;
    void refreshQueue();
    const timer = window.setInterval(() => void refreshQueue(), 1500);
    return () => {
      polling.active = false;
      polling.pending = false;
      polling.generation += 1;
      window.clearInterval(timer);
    };
  }, [queueOpen, refreshQueue]);
  useEffect(() => {
    const media = window.matchMedia?.('(prefers-color-scheme: dark)');
    if (!media) return;
    const sync = () => setSystemDark(media.matches);
    sync();
    media.addEventListener('change', sync);
    return () => media.removeEventListener('change', sync);
  }, []);
  useLayoutEffect(() => {
    const surface = appSurface.current;
    if (!surface) return;
    const inertSurface = surface as HTMLDivElement & { inert?: boolean };
    if (queueRestoreFrame.current !== null) {
      window.cancelAnimationFrame(queueRestoreFrame.current);
      queueRestoreFrame.current = null;
    }
    if (queueOpen) {
      const previousOverflow = document.body.style.overflow;
      surface.setAttribute('aria-hidden', 'true');
      inertSurface.inert = true;
      document.body.style.overflow = 'hidden';
      return () => {
        surface.removeAttribute('aria-hidden');
        inertSurface.inert = false;
        document.body.style.overflow = previousOverflow;
      };
    }
    surface.removeAttribute('aria-hidden');
    inertSurface.inert = false;
    const opener = queueOpener.current;
    if (opener) {
      queueRestoreFrame.current = window.requestAnimationFrame(() => {
        queueRestoreFrame.current = null;
        opener.focus();
      });
    }
    return () => {
      if (queueRestoreFrame.current !== null) window.cancelAnimationFrame(queueRestoreFrame.current);
    };
  }, [queueOpen]);
  const save = async (draft: Settings) => {
    try {
      const saved = await ipc.saveSettings(draft);
      setSettings(saved);
      setLocale(saved.language);
      if (saved.whisperModel !== settings?.whisperModel) setAdapters(await ipc.detectAdapters());
      setError(null);
      return saved;
    } catch (cause) {
      const domain =
        cause instanceof IpcError
          ? cause.domain
          : { code: 'IPC_FAILURE', messageKey: 'error.ipc', safeMessage: 'Local IPC failed.' };
      setError(domain);
      throw domain;
    }
  };
  const analyzePaths = async (paths: string[]) => {
    try {
      if (paths.length === 1 && (await tools.folder(paths[0])) === true) {
        setSelectedRoot(paths[0]);
        session.setSection('clean');
        return;
      }
      const result = await ipc.analyzePaths(paths);
      setVisited([]);
      setAssets(result);
      setAnalysisCount(result.length);
      setError(null);
    } catch (cause) {
      setError(
        cause instanceof IpcError
          ? cause.domain
          : { code: 'IPC_FAILURE', messageKey: 'error.ipc', safeMessage: 'Local IPC failed.' },
      );
    }
  };
  const navigate = (next: Section) => {
    if (['convert', 'forms', 'read', 'compare'].includes(next))
      setVisited((prev) => (prev.includes(next as Tool) ? prev : [...prev, next as Tool]));
    if (next === 'history' || next === 'home') refresh();
    session.setSection(next);
  };
  return (
    <div
      className={`shell ${sidebarCollapsed ? 'is-collapsed' : ''}`}
      data-theme={
        settings?.theme === 'system' ? (systemDark ? 'dark' : 'light') : settings?.theme === 'light' ? 'light' : 'dark'
      }
      data-reduced-motion={settings?.reducedMotion ? 'true' : 'false'}
    >
      <div className="app-surface" ref={appSurface}>
        <aside className="sidebar" aria-label={tr('app.name')}>
          <div className="brand spread">
            <span className="line">
              <Files size={23} />
              DocuPilot
            </span>
            <button
              className="icon-button"
              onClick={toggleSidebar}
              aria-label={sidebarCollapsed ? tr('sidebar.expand') : tr('sidebar.collapse')}
            >
              <Menu size={18} />
            </button>
          </div>
          <nav aria-label={tr('app.name')}>
            {navigation.map(({ id, icon: Icon }) => {
              const executable = isExecutableSection(id);
              return (
                <button
                  key={id}
                  className={activeSection === id ? 'nav-item active' : 'nav-item'}
                  disabled={!executable}
                  aria-describedby={!executable ? 'navigation-unavailable' : undefined}
                  onClick={() => navigate(id)}
                  aria-current={activeSection === id ? 'page' : undefined}
                  aria-label={tr(labels[id])}
                >
                  <Icon aria-hidden="true" size={18} />
                  <span>{tr(labels[id])}</span>
                </button>
              );
            })}
          </nav>
          <footer>
            <span>DocuPilot</span>
            <small>1.1.0</small>
          </footer>
        </aside>
        <main>
          <header className="topbar">
            <div>
              <h1>{tr(labels[activeSection])}</h1>
            </div>
            <button
              ref={queueTrigger}
              className="button secondary"
              onClick={(event) => {
                queueOpener.current = event.currentTarget;
                setQueueOpen(true);
              }}
            >
              <ListTodo size={17} />
              {tr('queue.open')}
            </button>
          </header>
          {error && (
            <div role="alert" className="inline-error">
              {error.messageKey === 'settings.invalid' ||
              error.messageKey === 'home.outputUnavailable' ||
              error.messageKey === 'error.ipc'
                ? tr(error.messageKey)
                : error.safeMessage}
            </div>
          )}
          <section className="workspace">
            {activeSection === 'home' && (
              <HomeWorkspace
                tr={tr}
                locale={locale}
                jobs={jobs}
                capabilities={capabilities}
                adapters={adapters}
                assets={assets}
                analysisCount={analysisCount}
                canOpenOutput={Boolean(settings?.outputDirectory.trim())}
                onAnalyzePaths={analyzePaths}
                onPickFiles={async () => {
                  if (!isTauri()) {
                    setError({ code: 'IPC_FAILURE', messageKey: 'error.ipc', safeMessage: 'Local IPC failed.' });
                    return;
                  }
                  try {
                    const selected = await open({ multiple: true, directory: false });
                    const paths = Array.isArray(selected) ? selected : selected ? [selected] : [];
                    if (paths.length) await analyzePaths(paths);
                  } catch {
                    setError({ code: 'IPC_FAILURE', messageKey: 'error.ipc', safeMessage: 'Local IPC failed.' });
                  }
                }}
                onPickFolder={async () => {
                  if (!isTauri()) {
                    setError({ code: 'IPC_FAILURE', messageKey: 'error.ipc', safeMessage: 'Local IPC failed.' });
                    return;
                  }
                  try {
                    const selected = await open({ multiple: false, directory: true });
                    if (typeof selected === 'string') {
                      setSelectedRoot(selected);
                      navigate('clean');
                    }
                  } catch {
                    setError({ code: 'IPC_FAILURE', messageKey: 'error.ipc', safeMessage: 'Local IPC failed.' });
                  }
                }}
                onRedetect={async () => {
                  if (!isTauri()) {
                    setError({ code: 'IPC_FAILURE', messageKey: 'error.ipc', safeMessage: 'Local IPC failed.' });
                    return;
                  }
                  try {
                    setAdapters(await ipc.detectAdapters());
                  } catch (cause) {
                    setError(
                      cause instanceof IpcError
                        ? cause.domain
                        : { code: 'IPC_FAILURE', messageKey: 'error.ipc', safeMessage: 'Local IPC failed.' },
                    );
                  }
                }}
                onOpenOutput={async () => {
                  if (!settings?.outputDirectory.trim()) return;
                  try {
                    await ipc.openOutputDirectory();
                  } catch (cause) {
                    setError(
                      cause instanceof IpcError
                        ? cause.domain
                        : { code: 'IPC_FAILURE', messageKey: 'error.ipc', safeMessage: 'Local IPC failed.' },
                    );
                  }
                }}
                onNavigate={navigate}
              />
            )}
            {visited.map((kind) => (
              <div key={kind} hidden={activeSection !== kind}>
                <DocumentTools
                  kind={kind}
                  tr={tr}
                  locale={locale}
                  initial={assets}
                  active={activeSection === kind}
                  settings={settings}
                  capabilities={capabilities}
                  adapters={adapters}
                  onJob={onJob}
                  refresh={refresh}
                />
              </div>
            ))}
            {activeSection === 'clean' && (
              <Cleaner tr={tr} refresh={refresh} initial={assets.map((a) => a.canonicalPath)} />
            )}
            {activeSection === 'history' && <History tr={tr} jobs={jobs} refresh={refresh} />}
            {activeSection === 'settings' && settings && (
              <SettingsWorkspace
                onRefresh={async () => setAdapters(await ipc.detectAdapters())}
                tr={tr}
                settings={settings}
                adapters={adapters}
                onSave={save}
              />
            )}
          </section>
        </main>
      </div>
      {queueOpen && <Queue tr={tr} jobs={jobs} close={() => setQueueOpen(false)} refresh={refreshQueue} />}
    </div>
  );
}

function Queue({
  tr,
  jobs,
  close,
  refresh,
}: {
  tr: (key: Parameters<typeof t>[1]) => string;
  jobs: Job[];
  close: () => void;
  refresh: () => Promise<void>;
}) {
  const dialog = useRef<HTMLElement>(null);
  const [actionError, setActionError] = useState(false);
  const closeButton = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    closeButton.current?.focus();
  }, []);
  const trap = (event: React.KeyboardEvent<HTMLElement>) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      close();
      return;
    }
    if (event.key !== 'Tab') return;
    const focusable = [
      ...(dialog.current?.querySelectorAll<HTMLElement>(
        'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])',
      ) ?? []),
    ];
    if (!focusable.length) return;
    const first = focusable[0],
      last = focusable.at(-1)!;
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  };
  return (
    <div
      className="queue-layer"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) close();
      }}
    >
      <aside
        ref={dialog}
        className="queue"
        role="dialog"
        aria-modal="true"
        aria-labelledby="queue-title"
        onKeyDown={trap}
      >
        <div className="queue-header">
          <h2 id="queue-title">{tr('queue.title')}</h2>
          <button ref={closeButton} className="icon-button" onClick={close} aria-label={tr('queue.close')}>
            <X size={18} />
          </button>
        </div>
        {actionError && <p role="alert">{tr('tool.failed')}</p>}
        {jobs.length ? (
          <ul className="jobs">
            {jobs.map((job) => (
              <li key={job.id}>
                <strong>{job.kind}</strong>
                <span>
                  {tr(`status.${job.state}` as Parameters<typeof t>[1])}{' '}
                  {job.progress != null ? Math.round(job.progress * 100) + '%' : null}
                </span>
                {job.error && <span role="alert">{job.error.safeMessage}</span>}
                {['queued', 'preparing', 'running', 'paused'].includes(job.state) && (
                  <button
                    className="button secondary"
                    type="button"
                    onClick={() =>
                      void ipc
                        .cancelJob(job.id)
                        .then(refresh)
                        .catch(() => {
                          setActionError(true);
                          void refresh();
                        })
                    }
                  >
                    {tr('convert.cancel')}
                  </button>
                )}
                {job.retryAvailable !== false && ['failed', 'cancelled'].includes(job.state) && (
                  <button
                    className="button secondary"
                    type="button"
                    onClick={() =>
                      void ipc
                        .retryJob(job.id)
                        .then(refresh)
                        .catch(() => {
                          setActionError(true);
                          void refresh();
                        })
                    }
                  >
                    {tr('queue.retry')}
                  </button>
                )}
                {job.state === 'completed' && job.rollbackAvailable && (
                  <button
                    className="button secondary"
                    type="button"
                    onClick={() =>
                      void ipc
                        .rollbackJob(job.id)
                        .then(refresh)
                        .catch(() => {
                          setActionError(true);
                          void refresh();
                        })
                    }
                  >
                    {tr('queue.rollback')}
                  </button>
                )}
              </li>
            ))}
          </ul>
        ) : (
          <p>{tr('queue.empty')}</p>
        )}
      </aside>
    </div>
  );
}
