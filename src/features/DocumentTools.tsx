import { useEffect, useRef, useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { ArrowDown, ArrowUp, FolderOpen, FilePlus2, X } from 'lucide-react';
import { FileDropzone } from '../components/primitives';
import { ipc, IpcError } from '../lib/ipc';
import { extension, failure, size, tools, type Result, type Tool, type Tr } from '../lib/tools';
import type { Adapter, Capability, FileAsset, Job, Settings } from '../types/domain';
import { isExecutableRoute } from '../app/availability';
import { ReaderSearch } from './ReaderSearch';
import { FormEditor } from './FormEditor';
import { Profile } from './Profile';
import { ConvertWorkspace } from './convert/ConvertWorkspace';

type Props = {
  kind: Tool;
  tr: Tr;
  locale: 'es' | 'en';
  initial: FileAsset[];
  active: boolean;
  settings: Settings | null;
  capabilities: Capability[];
  adapters: Adapter[];
  refresh: () => void;
  onJob: (job: Job) => void;
};
export function DocumentTools({
  kind,
  tr,
  initial,
  active,
  settings,
  capabilities,
  adapters,
  locale,
  refresh,
  onJob,
}: Props) {
  const [files, setFiles] = useState(initial),
    [dir, setDir] = useState(''),
    [route, setRoute] = useState(''),
    [mode, setMode] = useState<'batch' | 'merge' | 'extract' | 'rotate' | 'split' | 'images-pdf'>('batch');
  const [busy, setBusy] = useState(false),
    [error, setError] = useState(''),
    [outputs, setOutputs] = useState<Result[]>([]),
    [data, setData] = useState<Result>();
  const [quality, setQuality] = useState(90),
    [range, setRange] = useState('1'),
    [rotatePages, setRotatePages] = useState(''),
    [rotation, setRotation] = useState(90),
    [blockSize, setBlockSize] = useState(1),
    [voiceFormat, setVoiceFormat] = useState('wav'),
    [transcript, setTranscript] = useState('txt'),
    [lang, setLang] = useState(locale === 'es' ? 'spa' : 'eng'),
    [length, setLength] = useState(5);
  const [fold, setFold] = useState(false),
    [spaces, setSpaces] = useState(false),
    [key, setKey] = useState(''),
    [threshold, setThreshold] = useState(20);
  const [values, setValues] = useState<Record<string, string>>({}),
    [text, setText] = useState(''),
    [font, setFont] = useState(17),
    [wide, setWide] = useState(false);
  const [speed, setSpeed] = useState(160),
    [audio, setAudio] = useState('');
  const voiceAvailable = isExecutableRoute('text-to-audio', adapters);
  const [page, setPage] = useState(0);
  const editor = useRef<HTMLTextAreaElement>(null);
  const stop = useRef(false);
  const [paused, setPaused] = useState(false);
  const gate = useRef<{ ready: Promise<void>; resume: () => void }>();
  const resume = () => {
    gate.current?.resume();
    gate.current = undefined;
    setPaused(false);
  };
  const pause = () => {
    let resume!: () => void;
    const ready = new Promise<void>((resolve) => {
      resume = resolve;
    });
    gate.current = { ready, resume };
    setPaused(true);
  };
  useEffect(
    () => () => {
      stop.current = true;
      gate.current?.resume();
    },
    [],
  );
  const convert = kind === 'convert',
    forms = kind === 'forms',
    compare = kind === 'compare',
    read = kind === 'read';
  const reset = () => {
    setAudio('');
    setData(undefined);
    setValues({});
    setText('');
    setOutputs([]);
    setPage(0);
    setError('');
  };
  useEffect(() => {
    if (!active && read) window.speechSynthesis?.cancel();
  }, [active, read]);
  const change = (next: FileAsset[]) => {
    setFiles(next);
    reset();
  };
  const analyze = async (paths: string[]) => {
    if (busy || paths.length === 0) return;
    setBusy(true);
    try {
      const selection = await ipc.analyzePaths(paths);
      change(compare && selection.length === 1 && files.length === 1 ? [...files, ...selection] : selection);
    } catch (e) {
      setError(failure(tr, e));
    } finally {
      setBusy(false);
    }
  };
  const pick = async () => {
    try {
      const result = await open({ multiple: convert || compare });
      if (result) await analyze(Array.isArray(result) ? result : [result]);
    } catch (e) {
      setError(failure(tr, e));
    }
  };
  const compatible = capabilities.filter(
    (c) => isExecutableRoute(c.id, adapters) && files.every((a) => c.inputFormats.includes(extension(a))),
  );
  const selected = compatible.find((c) => c.id === route) ?? compatible[0];
  const destination = dir || settings?.outputDirectory || files[0]?.canonicalPath.replace(/[^/\\]+$/, '') || '';
  const runnable = convert
    ? files.length > 0 &&
      (mode === 'batch'
        ? !!selected
        : mode === 'images-pdf'
          ? files.length <= 50 && files.every((a) => ['jpg', 'png'].includes(extension(a)))
          : files.every((a) => a.extension === 'pdf') &&
            (mode === 'merge' ? files.length >= 2 && files.length <= 50 : files.length === 1) &&
            (mode !== 'split' || (Number.isInteger(blockSize) && blockSize > 0 && blockSize <= 300)))
    : files.length === (compare ? 2 : 1) && (!forms || ['pdf', 'jpg', 'png'].includes(extension(files[0])));
  const transcribing = convert && mode === 'batch' && selected?.id === 'audio-to-text';
  const voicing = convert && mode === 'batch' && selected?.id === 'text-to-audio';
  const mp3 = isExecutableRoute('wav-to-mp3', adapters);
  const options = {
    voiceFormat: mp3 ? voiceFormat : 'wav',
    transcript,
    speed,
    quality,
    range: mode === 'rotate' ? rotatePages.trim() : range,
    blockSize: mode === 'split' ? blockSize : 1,
    rotation,
    lang,
    length,
    fold,
    spaces,
    key,
    threshold,
    values,
    text,
  };
  const run = async (op: string, extra: Record<string, unknown> = {}) => {
    const params = { ...options, ...extra };
    setBusy(true);
    stop.current = false;
    setOutputs([]);
    setError('');
    const groups = convert && mode === 'batch' ? files.map((f) => [f]) : [files];
    const errors: string[] = [];
    const next = async () => {
      while (groups.length && !stop.current) {
        if (gate.current) {
          await gate.current.ready;
          continue;
        }
        const group = groups.shift()!;
        try {
          const result = await tools.run(op, group, destination, params).catch(async (e: unknown) => {
            if (!(e instanceof IpcError) || e.domain.code !== 'COLLISION') throw e;
            if (settings?.namingPolicy === 'ask' && window.confirm(group[0].name + '\n' + tr('tool.numberCopy')))
              return tools.run(op, group, destination, { ...params, numbered: true });
            if (settings?.namingPolicy === 'number') throw e;
            errors.push(group[0].name + ' · ' + tr('tool.skipExisting'));
          });
          if (!result) continue;
          if (result.audio) setAudio(result.audio);
          else if (result.path) setOutputs((prev) => [...prev, result]);
          else {
            setData(result);
            setPage(0);
            if (result.fields && !data?.fields)
              setValues(Object.fromEntries(result.fields.map((f) => [f.name, f.value])));
            if (result.pages) setText(result.pages.join('\n\n'));
          }
          onJob(result.job);
        } catch (e) {
          errors.push(group[0].name + ' · ' + failure(tr, e));
          if ((e as { domain?: { code?: string } }).domain?.code === 'CANCELLED') stop.current = true;
        }
      }
    };
    await Promise.all(Array.from({ length: Math.min(settings?.concurrency ?? 1, groups.length) }, next));
    resume();
    setError(errors.join('\n'));
    setBusy(false);
    refresh();
  };
  const listen = (selection = false) => {
    const start = editor.current?.selectionStart ?? 0,
      end = editor.current?.selectionEnd ?? 0;
    const content = selection ? text.slice(start, end > start ? end : undefined) : text;
    if (!content.trim()) return;
    if (voiceAvailable) {
      setAudio('');
      void run('speak', { text: content });
      return;
    }
    const voice = window.speechSynthesis?.getVoices().find((v) => v.localService && v.lang.startsWith(locale));
    if (!voice) {
      setError(tr('tool.speech'));
      return;
    }
    window.speechSynthesis.cancel();
    const utterance = new SpeechSynthesisUtterance(content);
    utterance.voice = voice;
    utterance.onerror = () => setError(tr('tool.speech'));
    window.speechSynthesis.speak(utterance);
  };
  const swap = (i: number, j: number) => {
    const copy = [...files];
    [copy[i], copy[j]] = [copy[j], copy[i]];
    change(copy);
  };
  const op = convert ? (mode === 'batch' ? selected?.id : mode) : forms ? 'fields' : kind;
  const visual =
    files.length === 2 &&
    files.every((f) => ['jpg', 'png', 'bmp', 'tiff', 'webp', 'heic', 'gif'].includes(extension(f)));
  const csv = files.length === 2 && files.every((f) => f.extension === 'csv');
  const label = (c: Capability) => tr(c.displayNameKey as Parameters<Tr>[0]);
  return (
    <>
      <fieldset className="tool" disabled={busy}>
        {convert ? (
          <div className="switch">
            {(['batch', 'merge', 'extract', 'rotate', 'split', 'images-pdf'] as const).map((m) => (
              <button
                key={m}
                aria-pressed={mode === m}
                onClick={() => {
                  setMode(m);
                  reset();
                }}
              >
                {tr(`tool.${m}`)}
              </button>
            ))}
          </div>
        ) : (
          <p className="sub">{tr(`tool.${kind as 'forms' | 'read' | 'compare'}Help`)}</p>
        )}
        {active && (
          <FileDropzone label={tr('tool.transfer')} onSelect={() => void pick()} onDropPaths={analyze}>
            <FilePlus2 size={24} />
            {tr('tool.transfer')}
          </FileDropzone>
        )}
        {files.length > 0 && (
          <div className="panel">
            {files.map((a, i) => (
              <div key={a.id} className="file-line">
                <strong>
                  {compare ? (i === 0 ? 'A · ' : 'B · ') : ''}
                  {a.name}
                </strong>
                <span className="sub">
                  {a.detectedMime} · {size(a.size)}
                </span>
                <div className="line">
                  {i > 0 && (
                    <button className="icon-button" aria-label={tr('tool.up')} onClick={() => swap(i, i - 1)}>
                      <ArrowUp size={16} />
                    </button>
                  )}
                  {i < files.length - 1 && (
                    <button className="icon-button" aria-label={tr('tool.down')} onClick={() => swap(i, i + 1)}>
                      <ArrowDown size={16} />
                    </button>
                  )}
                  <button
                    className="icon-button"
                    aria-label={tr('tool.clear') + ' ' + a.name}
                    onClick={() => change(files.filter((f) => f !== a))}
                  >
                    <X size={16} />
                  </button>
                </div>
              </div>
            ))}
            {!runnable && (
              <p role="alert">
                {tr(
                  convert && mode !== 'batch'
                    ? mode === 'images-pdf'
                      ? 'tool.albumHint'
                      : mode === 'merge'
                        ? 'tool.mergeHint'
                        : mode === 'split'
                          ? 'tool.splitHint'
                          : 'tool.onePdf'
                    : 'tool.format',
                )}
              </p>
            )}
          </div>
        )}
        <div className="line">
          {convert && mode === 'batch' && (
            <label>
              {tr('tool.route')}
              <select
                value={selected?.id ?? ''}
                onChange={(e) => {
                  setRoute(e.target.value);
                  reset();
                }}
              >
                {compatible.map((c) => (
                  <option key={c.id} value={c.id}>
                    {label(c)}
                  </option>
                ))}
              </select>
            </label>
          )}
          {convert && mode === 'batch' && selected && ['jpg', 'webp', 'mp4'].includes(selected.outputFormats[0]) && (
            <label>
              {tr('tool.quality')} · {quality}
              <input type="range" min={1} max={100} value={quality} onChange={(e) => setQuality(+e.target.value)} />
            </label>
          )}
          {convert && mode === 'rotate' && (
            <>
              <label>
                {tr('tool.angle')}
                <select value={rotation} onChange={(e) => setRotation(+e.target.value)}>
                  {[90, 180, 270].map((n) => (
                    <option key={n} value={n}>
                      {n}°
                    </option>
                  ))}
                </select>
              </label>
              <label>
                {tr('tool.rotatePages')}
                <input
                  value={rotatePages}
                  placeholder="1-3, 5"
                  maxLength={300}
                  onChange={(e) => setRotatePages(e.target.value)}
                />
              </label>
            </>
          )}
          {convert && mode === 'split' && (
            <label>
              {tr('tool.blockSize')}
              <input
                type="number"
                min={1}
                max={300}
                value={blockSize || ''}
                onChange={(e) => setBlockSize(+e.target.value)}
              />
            </label>
          )}
          {convert && mode === 'images-pdf' && (
            <>
              <label>
                {tr('tool.quality')} · {quality}
                <input type="range" min={1} max={100} value={quality} onChange={(e) => setQuality(+e.target.value)} />
              </label>
              <p className="sub">{tr('tool.albumHint')}</p>
            </>
          )}
          {convert && mode === 'extract' && (
            <label>
              {tr('tool.range')}
              <input value={range} onChange={(e) => setRange(e.target.value)} />
            </label>
          )}
          {voicing && (
            <>
              <label>
                {tr('tool.audioFormat')}
                <select value={options.voiceFormat} onChange={(e) => setVoiceFormat(e.target.value)}>
                  <option value="wav">WAV</option>
                  {mp3 && <option value="mp3">MP3</option>}
                </select>
              </label>
              <label>
                {tr('tool.rate')} · {speed}
                <input type="range" min={100} max={300} value={speed} onChange={(e) => setSpeed(+e.target.value)} />
              </label>
            </>
          )}
          {transcribing && (
            <label>
              {tr('tool.transcript')}
              <select value={transcript} onChange={(e) => setTranscript(e.target.value)}>
                {selected.outputFormats.map((fmt) => (
                  <option value={fmt} key={fmt}>
                    {fmt.toUpperCase()}
                  </option>
                ))}
              </select>
            </label>
          )}
          {(read ||
            forms ||
            transcribing ||
            compare ||
            (convert &&
              mode === 'batch' &&
              (selected?.inputFormats.includes('pdf') || selected?.id === 'text-to-audio'))) && (
            <label>
              {tr(transcribing || voicing ? 'settings.language' : 'tool.ocr')}
              <select
                value={lang}
                onChange={(e) => {
                  setLang(e.target.value);
                  if (!forms && !read) reset();
                }}
              >
                <option value="spa">Español</option>
                <option value="eng">English</option>
                {(!convert || selected?.id !== 'text-to-audio') && (
                  <option value="spa+eng">{transcribing ? tr('tool.auto') : 'Español + English'}</option>
                )}
              </select>
            </label>
          )}
          {read && (
            <label>
              {tr('tool.sentences')}
              <select value={length} onChange={(e) => setLength(+e.target.value)}>
                {[3, 5, 10].map((v) => (
                  <option key={v}>{v}</option>
                ))}
              </select>
            </label>
          )}
          {compare && !visual && (
            <>
              <label className="check">
                <input
                  type="checkbox"
                  checked={fold}
                  onChange={(e) => {
                    setFold(e.target.checked);
                    reset();
                  }}
                />
                {tr('tool.fold')}
              </label>
              <label className="check">
                <input
                  type="checkbox"
                  checked={spaces}
                  onChange={(e) => {
                    setSpaces(e.target.checked);
                    reset();
                  }}
                />
                {tr('tool.spaces')}
              </label>
            </>
          )}
          {csv && compare && (
            <label>
              {tr('tool.key')}
              <input
                value={key}
                onChange={(e) => {
                  setKey(e.target.value);
                  reset();
                }}
              />
            </label>
          )}
          {visual && compare && (
            <label>
              {tr('tool.threshold')} · {threshold}
              <input
                type="range"
                min={0}
                max={255}
                value={threshold}
                onChange={(e) => {
                  setThreshold(+e.target.value);
                  reset();
                }}
              />
            </label>
          )}
        </div>
        {convert && mode === 'batch' && selected && (
          <p className="sub">
            {['docx', 'pdf', 'html', 'epub', 'odt', 'mobi'].includes(selected.outputFormats[0]) &&
            selected.id !== 'tiff-to-pdf'
              ? tr('tool.loss')
              : tr('tool.copy')}{' '}
            {['pdf-to-jpg', 'pdf-to-png', 'pdf-to-svg', 'tiff-to-jpg'].includes(selected.id) && tr('tool.pagesZip')}
          </p>
        )}
        <div className="location">
          <label>
            {tr('convert.destination')}
            <input value={destination} onChange={(e) => setDir(e.target.value)} />
          </label>
          <button
            className="button secondary"
            onClick={() =>
              void open({ directory: true, multiple: false })
                .then((d) => {
                  if (d) setDir(d);
                })
                .catch((e) => setError(failure(tr, e)))
            }
          >
            <FolderOpen size={16} />
            {tr('tool.browse')}
          </button>
        </div>
        <button className="button" disabled={!runnable || (forms && !!data?.fields)} onClick={() => op && void run(op)}>
          {convert
            ? mode === 'batch'
              ? tr('convert.start')
              : tr(`tool.${mode}`)
            : tr(compare ? 'tool.compare' : read ? 'tool.read' : 'tool.forms')}
        </button>
        {forms && data?.fields && (
          <section className="panel">
            {!data.proof && (
              <>
                {' '}
                {data.fields.length ? (
                  <Profile tr={tr} values={values} apply={setValues} />
                ) : (
                  <p className="sub">{tr('tool.emptyForm')}</p>
                )}
                {data.fields.map((f) => (
                  <label key={f.name}>
                    {f.name}
                    {f.required ? ' *' : ''}
                    {f.choices.length ? (
                      <select
                        value={values[f.name]}
                        onChange={(e) => setValues({ ...values, [f.name]: e.target.value })}
                      >
                        <option value="">—</option>
                        {f.choices.map((c) => (
                          <option key={c}>{c}</option>
                        ))}
                      </select>
                    ) : (
                      <input
                        autoComplete="off"
                        required={f.required}
                        value={values[f.name] ?? ''}
                        onChange={(e) => setValues({ ...values, [f.name]: e.target.value })}
                      />
                    )}
                  </label>
                ))}
              </>
            )}
            <FormEditor
              busy={busy}
              data={data}
              valid={!data.fields.some((f) => f.required && (!values[f.name]?.trim() || values[f.name] === '/Off'))}
              tr={tr}
              run={run}
            />
          </section>
        )}
        {read && data?.pages && (
          <section className="panel">
            {data.scanned?.some((n) => !data.pages?.[n - 1]) && <p role="alert">{tr('tool.OCR')}</p>}
            <h2>{tr('tool.summary')}</h2>
            {data.summary?.map((s, i) => (
              <button
                className="sentence"
                key={i}
                onClick={() => {
                  const offset = data.pages!.slice(0, s.page - 1).reduce((sum, part) => sum + part.length + 2, 0);
                  const match = text.indexOf(s.text, offset);
                  const n = match < 0 ? text.indexOf(s.text) : match;
                  if (n >= 0) {
                    editor.current?.focus();
                    editor.current?.setSelectionRange(n, n + s.text.length);
                  }
                }}
              >
                {s.text}{' '}
                <small>
                  {tr('tool.page')} {s.page}
                </small>
              </button>
            ))}
            <div className="line">
              <label>
                {tr('tool.size')} · {font}
                <input type="range" min={14} max={36} value={font} onChange={(e) => setFont(+e.target.value)} />
              </label>
              <label className="check">
                <input type="checkbox" checked={wide} onChange={(e) => setWide(e.target.checked)} />
                {tr('tool.spacing')}
              </label>
              <span>
                {text.trim().split(/\s+/).filter(Boolean).length} {tr('tool.words')}
              </span>
            </div>
            <ReaderSearch active={active} tr={tr} editor={editor} text={text} />
            <textarea
              ref={editor}
              aria-label={tr('tool.reader')}
              value={text}
              className={wide ? 'reader wide' : 'reader'}
              style={{ fontSize: font }}
              onChange={(e) => {
                setText(e.target.value);
                setAudio('');
              }}
            />
            {voiceAvailable && (
              <label>
                {tr('tool.speed')} · {speed}
                <input type="range" min={100} max={300} value={speed} onChange={(e) => setSpeed(+e.target.value)} />
              </label>
            )}
            {active && audio && <audio controls autoPlay src={'data:audio/wav;base64,' + audio} />}
            <div className="line">
              <button className="button secondary" disabled={!text.trim()} onClick={() => listen()}>
                {tr('tool.listen')}
              </button>
              <button className="button secondary" disabled={!text.trim()} onClick={() => listen(true)}>
                {tr('tool.listenSelection')}
              </button>
              <button
                className="button secondary"
                onClick={() => {
                  setAudio('');
                  window.speechSynthesis?.cancel();
                }}
              >
                {tr('tool.stop')}
              </button>
              {[
                'txt',
                'md',
                'pdf',
                ...(voiceAvailable ? ['wav', ...(isExecutableRoute('wav-to-mp3', adapters) ? ['mp3'] : [])] : []),
              ].map((ext) => (
                <button key={ext} disabled={!text.trim()} className="button" onClick={() => void run('export-' + ext)}>
                  {tr('tool.export')} {ext.toUpperCase()}
                </button>
              ))}
            </div>
          </section>
        )}
        {compare && data?.rows && (
          <section className="panel">
            {data.images ? (
              <>
                <h2>
                  {data.pixels} {tr('tool.pixels')}
                </h2>
                <div className="images">
                  {data.images.map((img, i) => (
                    <figure key={i}>
                      <figcaption>{['A', 'B', tr('tool.diff')][i]}</figcaption>
                      <img alt={['A', 'B', tr('tool.diff')][i]} src={'data:image/png;base64,' + img} />
                    </figure>
                  ))}
                </div>
              </>
            ) : data.rows.length ? (
              <>
                <div className="spread">
                  <h2>
                    {page + 1} / {data.rows.length} {tr('tool.changed')}
                  </h2>
                  <div className="line">
                    <button
                      disabled={!page}
                      aria-label={tr('tool.up')}
                      className="icon-button"
                      onClick={() => setPage(page - 1)}
                    >
                      <ArrowUp />
                    </button>
                    <button
                      className="icon-button"
                      aria-label={tr('tool.down')}
                      disabled={page >= data.rows.length - 1}
                      onClick={() => setPage(page + 1)}
                    >
                      <ArrowDown />
                    </button>
                  </div>
                </div>
                <div className="diff">
                  {data.rows.slice(page, page + 20).map(([a, b, c, d], i) => (
                    <div className="pair" key={i}>
                      <pre>
                        <b>− A {a}</b>
                        {b}
                      </pre>
                      <pre>
                        <b>+ B {c}</b>
                        {d}
                      </pre>
                    </div>
                  ))}
                </div>
              </>
            ) : (
              <p>{tr('tool.same')}</p>
            )}
            <div className="line">
              {(visual ? ['html'] : csv ? ['html', 'pdf', 'csv'] : ['html', 'pdf']).map((ext) => (
                <button className="button secondary" key={ext} onClick={() => void run('report-' + ext)}>
                  {tr('tool.export')} {ext.toUpperCase()}
                </button>
              ))}
            </div>
          </section>
        )}
      </fieldset>
      {busy && (
        <div className="line" role="status">
          <progress />
          {tr('tool.working')}
          {files.length > 1 && convert && mode === 'batch' && (
            <>
              {files.length > (settings?.concurrency ?? 1) && (
                <button className="button secondary" onClick={paused ? resume : pause}>
                  {tr(paused ? 'tool.resumeBatch' : 'tool.pauseBatch')}
                </button>
              )}
              <button
                className="button secondary"
                onClick={() => {
                  stop.current = true;
                  resume();
                }}
              >
                {tr('tool.stop')}
              </button>
            </>
          )}
        </div>
      )}
      {error && (
        <p className="inline-error" role="alert">
          {error}
        </p>
      )}
      {outputs.map((r) => (
        <div className="panel spread" role="status" key={r.job.id}>
          <span>
            {tr('status.completed')} · {r.path}
          </span>
          <button
            className="button secondary"
            onClick={() => void tools.show(r.job.id).catch((e) => setError(failure(tr, e)))}
          >
            {tr('home.output')}
          </button>
        </div>
      ))}
      {convert && (
        <ConvertWorkspace
          tr={tr}
          settings={settings}
          capabilities={capabilities}
          adapters={adapters}
          onJob={onJob}
          onRoute={(id) => {
            setMode('batch');
            setRoute(id);
            if (files.some((a) => !capabilities.find((c) => c.id === id)?.inputFormats.includes(extension(a))))
              change([]);
            window.scrollTo(0, 0);
          }}
        />
      )}
    </>
  );
}
