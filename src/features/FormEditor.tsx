import { useRef, useState, type PointerEvent } from 'react';
import { ArrowLeft, ArrowRight, PenLine, Type, Trash2, ScanLine, Undo2, Redo2, ZoomIn, ZoomOut } from 'lucide-react';
import type { Result, Tr } from '../lib/tools';
import { useMarkHistory, type Mark } from './useMarkHistory';
import { useEditorLabels } from './editorLabels';
import './formEditor.css';

const clamp = (x: number, max: number) => Math.min(Math.max(x, 0), Math.max(0, max));
const fit = (m: Mark): Mark => ({ ...m, x: clamp(m.x, 1 - m.width), y: clamp(m.y, 1 - m.height) });
function SignaturePad({ tr, insert, cancel }: { tr: Tr; insert: (png: string) => void; cancel: () => void }) {
  const pad = useRef<HTMLCanvasElement>(null);
  const [ink, setInk] = useState(false);
  const [error, setError] = useState('');
  const [loading, setLoading] = useState(false);
  const labels = useEditorLabels();
  const pending = useRef(0);
  const [strokes, setStrokes] = useState<ImageData[]>([]);
  const remember = (ctx: CanvasRenderingContext2D) => {
    setStrokes([...strokes.slice(-7), ctx.getImageData(0, 0, 900, 300)]);
  };
  const hasInk = (image: ImageData) => {
    const pixels = image.data;
    for (let i = 0; i < pixels.length; i += 4) {
      if (pixels[i + 3] > 10 && Math.min(pixels[i], pixels[i + 1], pixels[i + 2]) < 248) return true;
    }
    return false;
  };
  const stopImport = () => {
    pending.current++;
    setLoading(false);
    setError('');
  };
  const position = (e: PointerEvent<HTMLCanvasElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    return [((e.clientX - r.left) * 900) / r.width, ((e.clientY - r.top) * 300) / r.height] as const;
  };
  const clear = () => {
    pad.current?.getContext('2d')?.clearRect(0, 0, 900, 300);
    setInk(false);
    setStrokes([]);
    stopImport();
  };
  const importPng = async (file?: File) => {
    if (!file) return;
    const id = ++pending.current;
    setLoading(true);
    setError('');
    try {
      if (file.type !== 'image/png' || file.size > 4000000) throw Error();
      const header = new DataView(await file.slice(0, 24).arrayBuffer());
      if (header.getUint32(0) !== 0x89504e47 || header.getUint32(16) * header.getUint32(20) > 10000000) throw Error();
      if (pending.current !== id || !pad.current) return;
      const img = await createImageBitmap(file);
      try {
        if (pending.current !== id || !pad.current) return;
        const ctx = pad.current.getContext('2d')!;
        const scale = Math.min(900 / img.width, 300 / img.height);
        const w = img.width * scale,
          h = img.height * scale;
        const original = ctx.getImageData(0, 0, 900, 300);
        ctx.clearRect(0, 0, 900, 300);
        ctx.drawImage(img, (900 - w) / 2, (300 - h) / 2, w, h);
        if (!hasInk(ctx.getImageData(0, 0, 900, 300))) {
          ctx.putImageData(original, 0, 0);
          setError(labels.noInk);
          return;
        }
        setStrokes([original]);
        setInk(true);
      } finally {
        img.close();
      }
    } catch {
      if (id === pending.current && pad.current) setError(tr('form.pngError'));
    } finally {
      if (id === pending.current && pad.current) setLoading(false);
    }
  };
  return (
    <div className="signature-pad">
      <p>{tr('form.disclaimer')}</p>
      <canvas
        width="900"
        height="300"
        aria-label={tr('form.draw')}
        ref={pad}
        onPointerDown={(e) => {
          if (!e.isPrimary || e.button !== 0) return;
          stopImport();
          e.currentTarget.setPointerCapture(e.pointerId);
          const ctx = e.currentTarget.getContext('2d')!;
          remember(ctx);
          ctx.beginPath();
          ctx.lineWidth = 4;
          ctx.lineCap = 'round';
          ctx.lineJoin = 'round';
          ctx.strokeStyle = '#152d53';
          const [x, y] = position(e);
          ctx.moveTo(x, y);
          ctx.lineTo(x + 0.01, y);
          ctx.stroke();
          setInk(true);
        }}
        onPointerMove={(e) => {
          if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
          const ctx = e.currentTarget.getContext('2d')!;
          ctx.lineTo(...position(e));
          ctx.stroke();
          setInk(true);
        }}
      />
      <div className="line">
        <label>
          {tr('form.png')}
          <input
            type="file"
            accept="image/png"
            onChange={(e) => {
              void importPng(e.target.files?.[0]);
              e.target.value = '';
            }}
          />
        </label>
        <button
          className="icon-button"
          aria-label={labels.undoStroke}
          disabled={loading || !strokes.length}
          onClick={() => {
            const previous = strokes.at(-1);
            setStrokes(strokes.slice(0, -1));
            if (!previous) return;
            pad.current!.getContext('2d')!.putImageData(previous, 0, 0);
            setInk(hasInk(previous));
            setError('');
          }}
        >
          <Undo2 size={18} />
        </button>
        <button className="button secondary" onClick={clear}>
          {tr('form.erase')}
        </button>
        <button className="button secondary" onClick={cancel}>
          {tr('tool.cancel')}
        </button>
        <button
          className="button"
          disabled={!ink || loading || !!error}
          onClick={() => insert(pad.current!.toDataURL('image/png').split(',')[1])}
        >
          {tr('form.insert')}
        </button>
      </div>
      {loading && <p role="status">{labels.loading}</p>}
      {error && <p role="alert">{error}</p>}
    </div>
  );
}

interface Props {
  tr: Tr;
  data: Result;
  valid: boolean;
  busy?: boolean;
  run: (op: string, extra?: Record<string, unknown>) => Promise<void>;
}
export function FormEditor({ tr, data, valid, run, busy = false }: Props) {
  const labels = useEditorLabels();
  const [zoom, setZoom] = useState(false);
  const edit = useRef(Symbol());
  const [selected, select] = useState(-1);
  const [drawing, setDrawing] = useState(false);
  const surface = useRef<SVGSVGElement>(null);
  const drag = useRef<{ x: number; y: number; mark: Mark; index: number }>();
  const page = data.formPage ?? 1,
    count = data.pageCount ?? 1;
  const w = data.pageWidth ?? 595,
    h = data.pageHeight ?? 842;
  const { marks, replace, undo, redo } = useMarkHistory(page);
  const tooLarge =
    marks.reduce(
      (size, m) => size + (m.kind === 'signature' ? m.value.length : new TextEncoder().encode(m.value).length),
      0,
    ) > 4_000_000;
  const current = marks[selected]?.page === page ? marks[selected] : undefined;
  const change = (index: number, mark: Mark) =>
    replace(
      marks.map((m, i) => (i === index ? fit(mark) : m)),
      edit.current,
    );
  const add = (m: Mark) => {
    if (busy || marks.length >= 100) return;
    replace([...marks, fit(m)]);
    select(marks.length);
    setDrawing(false);
  };
  const addText = (x = 0.1, y = 0.26, width = 0.29) => {
    const height = Math.min(0.07, Math.max(0.013, 16 / h));
    add({ kind: 'text', value: '', page, x, y: y - height, width, height });
  };
  const navigate = (n: number, suggest = false, proof = !!data.proof) => {
    select(-1);
    setDrawing(false);
    void run('fields', { formPage: n, suggest, proof, marks: proof ? marks : [] });
  };
  const hasSignature = marks.some((m) => m.kind === 'signature');
  const incomplete = marks.find((m) => !m.value.trim());
  const disabled = busy || tooLarge || !valid || !!incomplete || drawing || (!data.fields?.length && !marks.length);
  return (
    <>
      {data.preview ? (
        <div className="form-editor">
          <div className="spread">
            <div className="line">
              <button
                className="icon-button"
                disabled={drawing || page === 1}
                aria-label={tr('form.prev')}
                onClick={() => navigate(page - 1)}
              >
                <ArrowLeft size={17} />
              </button>
              {count === 1 ? (
                <strong>
                  {tr('tool.page')} {page} / {count}
                </strong>
              ) : (
                <label className="form-jump">
                  {tr('tool.page')}
                  <select
                    aria-label={labels.jump}
                    value={page}
                    disabled={drawing}
                    onChange={(e) => navigate(Number(e.target.value))}
                  >
                    {Array.from({ length: count }, (_, i) => (
                      <option key={i} value={i + 1}>
                        {i + 1} / {count}
                        {marks.some((m) => m.page === i + 1) ? ' •' : ''}
                      </option>
                    ))}
                  </select>
                </label>
              )}
              <button
                className="icon-button"
                disabled={drawing || page === count}
                aria-label={tr('form.next')}
                onClick={() => navigate(page + 1)}
              >
                <ArrowRight size={17} />
              </button>
            </div>
            <div className="line">
              <span className="sub">
                {tr('form.additions')} · {marks.length} / 100
              </span>
              {!data.proof && (
                <>
                  <button
                    className="icon-button"
                    aria-label={labels.undo}
                    title={labels.undo}
                    disabled={!undo || drawing}
                    onClick={() => {
                      undo?.();
                      select(-1);
                    }}
                  >
                    <Undo2 size={18} />
                  </button>
                  <button
                    className="icon-button"
                    aria-label={labels.redo}
                    title={labels.redo}
                    disabled={!redo || drawing}
                    onClick={() => {
                      redo?.();
                      select(-1);
                    }}
                  >
                    <Redo2 size={18} />
                  </button>
                </>
              )}
            </div>
          </div>
          <div className="line">
            {!data.proof && (
              <>
                <button
                  className="button secondary"
                  disabled={marks.length >= 100 || drawing}
                  onClick={() => addText()}
                >
                  <Type size={16} />
                  {tr('form.addText')}
                </button>
                <button
                  className="button secondary"
                  disabled={marks.length >= 100 || drawing}
                  onClick={() => setDrawing(true)}
                >
                  <PenLine size={16} />
                  {tr('form.signature')}
                </button>
                <button
                  className="button secondary"
                  disabled={drawing}
                  onClick={() => navigate(page, !data.suggestions)}
                >
                  <ScanLine size={16} />
                  {tr(data.suggestions ? 'form.hide' : 'form.detect')}
                </button>
              </>
            )}
            <button
              className="button secondary review-toggle"
              disabled={!data.proof && disabled}
              onClick={() => navigate(page, false, !data.proof)}
            >
              {tr(data.proof ? 'form.edit' : 'form.review')}
            </button>
            {data.proof && (
              <>
                <strong>{tr('form.review')}</strong>
                <button className="button secondary" onClick={() => setZoom(!zoom)}>
                  {zoom ? <ZoomOut size={16} /> : <ZoomIn size={16} />}
                  {zoom ? labels.fit : labels.enlarge}
                </button>
              </>
            )}
          </div>
          {drawing && (
            <SignaturePad
              tr={tr}
              cancel={() => setDrawing(false)}
              insert={(value) => {
                const width = Math.min(0.28, (1.5 * h) / w);
                add({ page, kind: 'signature', value, x: 0.1, y: 0.64, width, height: (width * w) / (3 * h) });
              }}
            />
          )}
          {data.suggestions && (
            <div className="suggestions">
              <p className="sub">{data.suggestions.length ? tr('form.suggestions') : tr('form.noLines')}</p>
              {data.suggestions.map((s, i) => (
                <button
                  key={i}
                  disabled={drawing || marks.length >= 100}
                  className="button secondary"
                  onClick={() => addText(s.x, s.y, s.width)}
                >
                  {i + 1} · {s.label || tr('form.line')}
                  {s.confidence != null ? ' · ' + s.confidence + '%' : ''}
                </button>
              ))}
            </div>
          )}
          {current && !drawing && (
            <div className="mark-controls">
              {current.kind === 'text' && (
                <label>
                  {tr('form.content')}
                  <input
                    key={selected}
                    autoFocus
                    onFocus={() => {
                      edit.current = Symbol();
                    }}
                    maxLength={250}
                    value={current.value}
                    onChange={(e) => {
                      const value = e.target.value;
                      const ctx = document.createElement('canvas').getContext('2d')!;
                      ctx.font = '100px sans-serif';
                      const width = Math.max(
                        0.035,
                        Math.min(
                          0.97,
                          ((ctx.measureText(value || '    ').width / 100) * current.height * h * 0.78) / w,
                        ),
                      );
                      change(selected, { ...current, value, width });
                    }}
                  />
                </label>
              )}
              <div className="line">
                {(['x', 'y', 'width'] as const).map((axis) => {
                  const bound =
                    axis === 'x'
                      ? 1 - current.width
                      : axis === 'y'
                        ? 1 - current.height
                        : Math.min(0.99, (current.width / current.height) * 0.95);
                  return (
                    <label key={axis}>
                      {tr(`form.${axis}`)} · {Math.round(current[axis] * 100)}%
                      <input
                        type="range"
                        min={axis === 'width' ? 0.02 : 0}
                        max={bound}
                        step=".001"
                        onFocus={() => {
                          edit.current = Symbol();
                        }}
                        onPointerDown={() => {
                          edit.current = Symbol();
                        }}
                        value={current[axis]}
                        onChange={(e) => {
                          const v = +e.target.value;
                          change(
                            selected,
                            axis === 'width'
                              ? { ...current, width: v, height: (current.height * v) / current.width }
                              : { ...current, [axis]: v },
                          );
                        }}
                      />
                    </label>
                  );
                })}
                <button
                  className="icon-button"
                  aria-label={tr('form.remove')}
                  onClick={() => {
                    replace(marks.filter((_, i) => i !== selected));
                    select(-1);
                  }}
                >
                  <Trash2 size={18} />
                </button>
              </div>
            </div>
          )}
          {data.proof ? (
            <img
              className={zoom ? 'paper proof proof-large' : 'paper proof'}
              alt={tr('form.review')}
              src={'data:image/png;base64,' + data.preview}
            />
          ) : (
            <>
              <p className="sub">{tr('form.hint')}</p>
              <svg
                className="paper"
                ref={surface}
                viewBox={`0 0 ${w} ${h}`}
                aria-label={tr('form.preview')}
                onPointerMove={(e) => {
                  if (busy || !drag.current || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
                  const rect = e.currentTarget.getBoundingClientRect(),
                    { index, x, y, mark } = drag.current;
                  change(index, {
                    ...mark,
                    x: mark.x + (e.clientX - x) / rect.width,
                    y: mark.y + (e.clientY - y) / rect.height,
                  });
                }}
                onLostPointerCapture={() => {
                  drag.current = undefined;
                }}
              >
                <image
                  width={w}
                  height={h}
                  preserveAspectRatio="none"
                  href={'data:image/png;base64,' + data.preview}
                  onPointerDown={(e) => {
                    if (drawing || busy || e.button !== 0 || !e.isPrimary) return;
                    const r = surface.current!.getBoundingClientRect();
                    addText((e.clientX - r.left) / r.width, (e.clientY - r.top) / r.height);
                  }}
                />
                {data.suggestions?.map((s, i) => (
                  <g key={i} className="suggested-line" onClick={() => !drawing && addText(s.x, s.y, s.width)}>
                    <rect x={s.x * w} y={s.y * h - 15} width={s.width * w} height={15} />
                    <text x={s.x * w + 1} y={s.y * h - 3} fontSize="10">
                      {i + 1}
                    </text>
                  </g>
                ))}
                {marks.map((m, i) =>
                  m.page !== page ? null : (
                    <g
                      key={i}
                      transform={`translate(${m.x * w} ${m.y * h})`}
                      className="placed-mark"
                      onPointerDown={(e) => {
                        if (drawing || busy || e.button !== 0 || !e.isPrimary) return;
                        edit.current = Symbol();
                        select(i);
                        surface.current!.setPointerCapture(e.pointerId);
                        drag.current = { index: i, x: e.clientX, y: e.clientY, mark: m };
                      }}
                    >
                      <rect
                        width={m.width * w}
                        height={m.height * h}
                        fill={selected === i ? '#a2c6ff48' : 'transparent'}
                        stroke={selected === i ? '#1d57b4' : '#657e92'}
                        strokeDasharray={selected === i ? '' : '3 2'}
                      />
                      {m.kind === 'text' ? (
                        <text
                          fill="black"
                          y={m.height * h * 0.78}
                          fontSize={m.height * h * 0.78}
                          textLength={m.width * w}
                          lengthAdjust="spacingAndGlyphs"
                          xmlSpace="preserve"
                        >
                          {m.value}
                        </text>
                      ) : (
                        <image width={m.width * w} height={m.height * h} href={'data:image/png;base64,' + m.value} />
                      )}
                    </g>
                  ),
                )}
              </svg>
              <div className="line">
                {marks.map((m, i) =>
                  m.page !== page ? null : (
                    <button
                      className="button secondary"
                      key={i}
                      disabled={drawing}
                      aria-pressed={selected === i}
                      onClick={() => select(i)}
                    >
                      {i + 1} ·{' '}
                      {m.kind === 'signature' ? tr('form.signature') : m.value.slice(0, 24) || tr('form.content')}
                    </button>
                  ),
                )}
              </div>
            </>
          )}
        </div>
      ) : (
        <p className="sub">{tr('form.noPreview')}</p>
      )}
      {tooLarge && <p role="alert">{labels.tooLarge}</p>}
      {incomplete && (
        <p role="status">
          {tr('form.incomplete')} · {tr('tool.page')} {incomplete.page}
        </p>
      )}
      {hasSignature && <p>{tr('form.disclaimer')}</p>}
      <button className="button" disabled={disabled} onClick={() => void run('fill', { marks })}>
        {tr('tool.fill')}
      </button>
    </>
  );
}
