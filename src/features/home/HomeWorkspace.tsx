import { FileCard, FileDropzone } from '../../components/primitives';
import {
  ArrowUpRight,
  ArrowLeftRight,
  ClipboardPenLine,
  FolderOpen,
  FolderSearch,
  BookOpen,
  Columns2,
  History,
  RefreshCw,
  FilePlus2,
  ShieldCheck,
} from 'lucide-react';
import { t } from '../../i18n';
import type { Section } from '../../stores/session';
import type { Adapter, Capability, FileAsset, Job } from '../../types/domain';
import { capabilityCounts } from './homeUtils';

type Translate = (key: Parameters<typeof t>[1]) => string;

function formatBytes(bytes: number, locale: 'es' | 'en', translate: Translate): string {
  return `${new Intl.NumberFormat(locale).format(bytes)} ${translate('home.bytes')}`;
}

const homeActions = [
  { section: 'convert' as const, label: 'nav.convert' as const },
  { section: 'forms' as const, label: 'nav.forms' as const },
  { section: 'clean' as const, label: 'nav.clean' as const },
  { section: 'read' as const, label: 'nav.read' as const },
  { section: 'compare' as const, label: 'nav.compare' as const },
];

export function HomeWorkspace({
  tr,
  locale,
  jobs,
  capabilities,
  adapters,
  assets,
  analysisCount,
  canOpenOutput,
  onAnalyzePaths,
  onPickFiles,
  onPickFolder,
  onRedetect,
  onOpenOutput,
  onNavigate,
}: {
  tr: Translate;
  locale: 'es' | 'en';
  jobs: Job[];
  capabilities: Capability[];
  adapters: Adapter[];
  assets: FileAsset[];
  analysisCount: number | null;
  canOpenOutput: boolean;
  onAnalyzePaths: (paths: string[]) => Promise<void>;
  onPickFiles: () => Promise<void>;
  onPickFolder: () => Promise<void>;
  onRedetect: () => Promise<void>;
  onOpenOutput: () => Promise<void>;
  onNavigate: (section: Section) => void;
}) {
  const counts = capabilityCounts(capabilities, adapters);
  const icons = [ArrowLeftRight, ClipboardPenLine, FolderSearch, BookOpen, Columns2];
  return (
    <div className="dashboard">
      <div className="dash-head">
        <h2 className="lede">{tr('home.title')}</h2>
      </div>
      <div className="intake">
        <FileDropzone label={tr('home.drop')} onSelect={() => void onPickFiles()} onDropPaths={onAnalyzePaths}>
          <span className="paper-stack">
            <FilePlus2 size={36} strokeWidth={1.45} />
          </span>
          <strong>{tr('tool.drop')}</strong>
          <span className="sub">{tr('tool.hint')}</span>
          <span className="button">{tr('tool.choose')}</span>
        </FileDropzone>
        <button className="button secondary folder" type="button" onClick={() => void onPickFolder()}>
          <FolderOpen size={17} />
          {tr('home.folder')}
        </button>
      </div>
      {analysisCount !== null && (
        <p role="status">
          {analysisCount} {tr('home.analyzed')}
        </p>
      )}
      {!!assets.length && (
        <div className="capability-grid">
          {assets.map((asset) => (
            <FileCard
              key={asset.id}
              name={asset.name}
              mime={asset.detectedMime}
              size={formatBytes(asset.size, locale, tr)}
            />
          ))}
        </div>
      )}
      <div className="shortcuts">
        {homeActions.map(({ section, label }, i) => {
          const Icon = icons[i];
          return (
            <button key={section} onClick={() => onNavigate(section)}>
              <Icon size={23} strokeWidth={1.65} />
              <ArrowUpRight size={16} />
              <span>{tr(label)}</span>
            </button>
          );
        })}
      </div>
      <div className="home-bottom">
        <section className="panel">
          <div className="spread">
            <h2>{tr('home.recent')}</h2>
            <button
              className="icon-button"
              title={tr('tool.recent')}
              aria-label={tr('tool.recent')}
              onClick={() => onNavigate('history')}
            >
              <History size={18} />
            </button>
          </div>
          {jobs.length ? (
            <ul className="jobs">
              {jobs.slice(0, 4).map((job) => (
                <li key={job.id}>
                  <strong>{job.kind}</strong>
                  <span>{tr(`status.${job.state}`)}</span>
                </li>
              ))}
            </ul>
          ) : (
            <div className="blank">
              <History size={23} />
              {tr('queue.empty')}
            </div>
          )}
        </section>
        <section className="panel">
          <div className="spread">
            <h2>{tr('home.capabilitySummary')}</h2>
            <button
              className="icon-button"
              aria-label={tr('home.dependencies')}
              title={tr('home.dependencies')}
              onClick={() => void onRedetect()}
            >
              <RefreshCw size={16} />
            </button>
          </div>
          <dl className="capability-summary">
            <div>
              <dt>{tr('home.executable')}</dt>
              <dd>{counts.available}</dd>
            </div>
            <div>
              <dt>{tr('home.unavailable')}</dt>
              <dd>{counts['requires-installation']}</dd>
            </div>
            <div>
              <dt>{tr('home.executionError')}</dt>
              <dd>{counts.error}</dd>
            </div>
          </dl>
        </section>
      </div>
      <div className="spread sub">
        <span className="line">
          <ShieldCheck size={16} />
          {tr('home.local')}
        </span>
        <button
          className="icon-button"
          disabled={!canOpenOutput}
          aria-describedby={!canOpenOutput ? 'output-unavailable' : undefined}
          onClick={() => void onOpenOutput()}
        >
          <FolderOpen size={16} />
          {tr('home.output')}
        </button>
        {!canOpenOutput && (
          <span className="sr-only" id="output-unavailable">
            {tr('home.outputUnavailable')}
          </span>
        )}
      </div>
    </div>
  );
}
