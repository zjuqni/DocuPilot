import { useEffect, useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { call } from '../../lib/ipc';
import { InlineError, Toast } from '../../components/primitives';
import { t } from '../../i18n';
import type { Adapter, DomainError, Settings } from '../../types/domain';
import { restoreSafeValue } from './settingsUtils';

type Translate = (key: Parameters<typeof t>[1]) => string;
const numeric = (value: string, fallback: number, min: number, max?: number) => {
  const parsed = Number(value);
  return Number.isFinite(parsed) && parsed >= min && (max === undefined || parsed <= max) ? parsed : fallback;
};

export function SettingsWorkspace({
  tr,
  settings,
  adapters,
  onSave,
  onRefresh,
}: {
  tr: Translate;
  settings: Settings;
  adapters: Adapter[];
  onRefresh?: () => Promise<void>;
  onSave: (draft: Settings) => Promise<Settings>;
}) {
  const [installing, setInstalling] = useState(false);
  const [progress, setProgress] = useState('');
  const windows = navigator.userAgent.includes('Windows');
  const install = async () => {
    if (installing || !window.confirm(tr('settings.installConfirm'))) return;
    setInstalling(true);
    setProgress(tr('settings.downloading'));
    let stop: (() => void) | undefined;
    try {
      stop = await listen<string>('engine-progress', (event) => setProgress(event.payload));
      await call('install_engines');
      await onRefresh?.();
      setProgress(tr('settings.installed'));
    } catch {
      setProgress(tr('settings.installFailed'));
    } finally {
      stop?.();
      setInstalling(false);
    }
  };
  const portable = adapters.some((a) => a.safeCommand === 'fixed');
  const [draft, setDraft] = useState(settings);
  const [error, setError] = useState<DomainError | null>(null);
  const [saved, setSaved] = useState(false);
  useEffect(() => setDraft(settings), [settings]);
  useEffect(() => {
    if (!saved) return;
    const id = window.setTimeout(() => setSaved(false), 4000);
    return () => window.clearTimeout(id);
  }, [saved]);
  const choose = async (
    key: keyof Pick<Settings, 'outputDirectory' | 'recoveryDirectory' | 'whisperModel' | 'voice'>,
    directory: boolean,
  ) => {
    if (!isTauri()) {
      setError({ code: 'IPC_FAILURE', messageKey: 'error.ipc', safeMessage: 'Local IPC failed.' });
      return;
    }
    try {
      const picked = await open({ directory, multiple: false });
      if (typeof picked === 'string') setDraft((value) => ({ ...value, [key]: picked }));
    } catch {
      setError({ code: 'IPC_FAILURE', messageKey: 'error.ipc', safeMessage: 'Local IPC failed.' });
    }
  };
  const chooseAdapter = async (id: string) => {
    if (!isTauri()) {
      setError({ code: 'IPC_FAILURE', messageKey: 'error.ipc', safeMessage: 'Local IPC failed.' });
      return;
    }
    try {
      const picked = await open({ directory: false, multiple: false });
      if (typeof picked === 'string')
        setDraft((value) => ({ ...value, adapterPaths: { ...value.adapterPaths, [id]: picked } }));
    } catch {
      setError({ code: 'IPC_FAILURE', messageKey: 'error.ipc', safeMessage: 'Local IPC failed.' });
    }
  };
  const safeError =
    error?.messageKey === 'settings.invalid'
      ? tr('settings.invalid')
      : error?.messageKey === 'error.ipc'
        ? tr('error.ipc')
        : (error?.safeMessage ?? null);
  const restore = error ? restoreSafeValue(error) : null;
  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        void onSave(draft)
          .then((next) => {
            setDraft(next);
            setError(null);
            setSaved(true);
          })
          .catch((cause: DomainError) => setError(cause));
      }}
    >
      <h2>{tr('settings.title')}</h2>
      {error && (
        <InlineError>
          {safeError}
          {restore && (
            <button
              type="button"
              className="button secondary"
              onClick={() => {
                setDraft(restore);
                setError(null);
              }}
            >
              {tr('settings.restore')}
            </button>
          )}
        </InlineError>
      )}
      {saved && (
        <Toast>
          <span>{tr('settings.saved')}</span>
          <button type="button" aria-label={tr('settings.dismiss')} onClick={() => setSaved(false)}>
            ×
          </button>
        </Toast>
      )}
      <label>
        {tr('settings.language')}
        <select
          value={draft.language}
          onChange={(e) => setDraft({ ...draft, language: e.target.value as Settings['language'] })}
        >
          <option value="es">{tr('lang.es')}</option>
          <option value="en">{tr('lang.en')}</option>
        </select>
      </label>
      <label>
        {tr('settings.theme')}
        <select
          value={draft.theme}
          onChange={(e) => setDraft({ ...draft, theme: e.target.value as Settings['theme'] })}
        >
          <option value="dark">{tr('theme.dark')}</option>
          <option value="light">{tr('theme.light')}</option>
          <option value="system">{tr('theme.system')}</option>
        </select>
      </label>
      <PathControl
        label={tr('settings.outputDirectory')}
        value={draft.outputDirectory}
        emptyLabel={tr('settings.emptyValue')}
        chooseLabel={tr('settings.chooseDirectory')}
        onChoose={() => void choose('outputDirectory', true)}
      />
      <label>
        {tr('settings.namingPolicy')}
        <select
          value={draft.namingPolicy}
          onChange={(e) => setDraft({ ...draft, namingPolicy: e.target.value as Settings['namingPolicy'] })}
        >
          <option value="number">{tr('settings.naming.number')}</option>
          <option value="ask">{tr('settings.naming.ask')}</option>
          <option value="skip">{tr('settings.naming.skip')}</option>
        </select>
      </label>
      <NumberControl
        label={tr('settings.concurrency')}
        value={draft.concurrency}
        min={1}
        max={4}
        onValue={(concurrency) => setDraft({ ...draft, concurrency })}
      />
      {!portable && (
        <PathControl
          label={tr('settings.recoveryDirectory')}
          value={draft.recoveryDirectory}
          emptyLabel={tr('settings.emptyValue')}
          chooseLabel={tr('settings.chooseDirectory')}
          onChoose={() => void choose('recoveryDirectory', true)}
        />
      )}
      <NumberControl
        label={tr('settings.recoveryLimit')}
        value={draft.recoveryLimitMb}
        min={1}
        onValue={(recoveryLimitMb) => setDraft({ ...draft, recoveryLimitMb })}
      />
      <NumberControl
        label={tr('settings.historyRetention')}
        value={draft.historyRetentionDays}
        min={1}
        onValue={(historyRetentionDays) => setDraft({ ...draft, historyRetentionDays })}
      />
      {!portable && (
        <NumberControl
          label={tr('settings.temporaryRetention')}
          value={draft.temporaryRetentionDays}
          min={1}
          onValue={(temporaryRetentionDays) => setDraft({ ...draft, temporaryRetentionDays })}
        />
      )}
      {windows && (
        <section className="panel">
          <h3>{tr('settings.engines')}</h3>
          <p>{tr('settings.engineInfo')}</p>
          <button type="button" className="button" disabled={installing} onClick={() => void install()}>
            {tr(installing ? 'settings.downloading' : 'settings.install')}
          </button>
          {progress && <p role="status">{progress}</p>}
        </section>
      )}
      <h3>{tr('settings.detectedTools')}</h3>
      {adapters.map((adapter) => (
        <section key={adapter.id} className="capability">
          <strong>{adapter.id}</strong>
          <span>
            {tr(
              adapter.status === 'available'
                ? 'capabilities.available'
                : adapter.status === 'error'
                  ? 'capabilities.error'
                  : 'capabilities.required',
            )}
          </span>
          {adapter.safeCommand === 'fixed' || adapter.id === 'docupilot' ? (
            <span>{adapter.path}</span>
          ) : (
            <>
              <span>{adapter.version ?? tr('settings.versionUnknown')}</span>
              <span>
                {draft.adapterPaths[adapter.id] ? tr('settings.customPathSet') : tr('settings.customPathEmpty')}
              </span>
              <button type="button" className="button secondary" onClick={() => void chooseAdapter(adapter.id)}>
                {tr('settings.chooseExecutable')}
              </button>
              <button
                type="button"
                className="button secondary"
                onClick={() =>
                  setDraft((value) => {
                    const adapterPaths = { ...value.adapterPaths };
                    delete adapterPaths[adapter.id];
                    return { ...value, adapterPaths };
                  })
                }
              >
                {tr('settings.clear')}
              </button>
            </>
          )}
        </section>
      ))}
      <PathControl
        label={tr('settings.whisperModel')}
        value={draft.whisperModel}
        emptyLabel={tr('settings.emptyValue')}
        chooseLabel={tr('settings.chooseFile')}
        onChoose={() => void choose('whisperModel', false)}
      />
      {draft.whisperModel && (
        <button type="button" className="button" onClick={() => setDraft({ ...draft, whisperModel: '' })}>
          {tr('settings.clear')}
        </button>
      )}
      {!portable && (
        <>
          <PathControl
            label={tr('settings.voice')}
            value={draft.voice}
            emptyLabel={tr('settings.emptyValue')}
            chooseLabel={tr('settings.chooseFile')}
            onChoose={() => void choose('voice', false)}
          />
          <label>
            {tr('settings.ocrPackages')}
            <input
              value={draft.ocrPackages.join(', ')}
              onChange={(e) =>
                setDraft({
                  ...draft,
                  ocrPackages: e.target.value
                    .split(',')
                    .map((item) => item.trim())
                    .filter(Boolean),
                })
              }
            />
          </label>
        </>
      )}
      <label>
        <input
          type="checkbox"
          checked={draft.reducedMotion}
          onChange={(e) => setDraft({ ...draft, reducedMotion: e.target.checked })}
        />
        {tr('settings.reducedMotion')}
      </label>
      <button className="button" type="submit">
        {tr('settings.save')}
      </button>
    </form>
  );
}
function PathControl({
  label,
  value,
  emptyLabel,
  chooseLabel,
  onChoose,
}: {
  label: string;
  value: string;
  emptyLabel: string;
  chooseLabel: string;
  onChoose: () => void;
}) {
  return (
    <label>
      {label}
      <output>{value || emptyLabel}</output>
      <button type="button" className="button secondary" onClick={onChoose}>
        {chooseLabel}
      </button>
    </label>
  );
}
function NumberControl({
  label,
  value,
  min,
  max,
  onValue,
}: {
  label: string;
  value: number;
  min: number;
  max?: number;
  onValue: (value: number) => void;
}) {
  return (
    <label>
      {label}
      <input
        type="number"
        min={min}
        max={max}
        value={value}
        onChange={(e) => onValue(numeric(e.target.value, value, min, max))}
      />
    </label>
  );
}
