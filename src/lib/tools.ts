import type { TranslationKey } from '../i18n';
import type { FileAsset, Job } from '../types/domain';
import { call, IpcError } from './ipc';
export type Tr = (key: TranslationKey) => string;
export type Tool = 'convert' | 'forms' | 'read' | 'compare';
export interface Result {
  job: Job;
  audio?: string;
  path?: string;
  pages?: string[];
  summary?: { page: number; text: string }[];
  scanned?: number[];
  proof?: boolean;
  formPage?: number;
  pageWidth?: number;
  pageHeight?: number;
  pageCount?: number;
  preview?: string;
  suggestions?: { x: number; y: number; width: number; label: string; confidence: number | null }[];
  fields?: { name: string; value: string; choices: string[]; required: boolean }[];
  rows?: [number | null, string, number | null, string][];
  images?: string[];
  pixels?: number;
}
export interface Scan {
  count: number;
  skipped: number;
  bytes: number;
  types: Record<string, number>;
  duplicates: Record<string, { path: string; keep: string; hash: string; size: number }>;
  issues: { path: string; size: number; reason: 'empty' | 'large' | 'old' }[];
}
export interface Recovery {
  id: string;
  path: string;
  date: string;
  size: number;
}
export const tools = {
  run: (op: string, assets: FileAsset[], destination: string, options: Record<string, unknown>) =>
    call<Result>('run_tool', { request: { op, assets, destination, options } }),
  folder: (path: string) => call<boolean>('classify_drop', { path }),
  scan: (root: string, threshold: number) => call<Scan>('scan_folder', { root, threshold }),
  recoveries: () => call<Recovery[]>('recoveries'),
  move: (id: string) => call('move_duplicate', { id }),
  restore: (id: string, folder?: string) => call('restore_file', { id, folder }),
  forget: (id: string) => call('forget_job', { id }),
  show: (jobId: string) => call('show_output', { jobId }),
};
export function failure(tr: Tr, e: unknown) {
  return (e instanceof IpcError && tr(('tool.' + e.domain.code) as TranslationKey)) || tr('tool.failed');
}
export const size = (n: number) =>
  n >= 1048576 ? (n / 1048576).toFixed(1) + ' MB' : n >= 1024 ? (n / 1024).toFixed(1) + ' KB' : n + ' B';
export const extension = (a: FileAsset) =>
  (
    ({
      dng: 'raw',
      nef: 'raw',
      arw: 'raw',
      cr2: 'raw',
      cr3: 'raw',
      orf: 'raw',
      raf: 'raw',
      rw2: 'raw',
      jpeg: 'jpg',
      tif: 'tiff',
      markdown: 'md',
      htm: 'html',
      aif: 'aiff',
      heif: 'heic',
    }) as Record<string, string>
  )[a.extension] ?? a.extension;
