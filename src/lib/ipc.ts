import { invoke } from '@tauri-apps/api/core';
import type {
  Adapter,
  Capability,
  DomainError,
  ExternalPdfProviderSelection,
  FileAsset,
  Job,
  Settings,
  TxtToDocxRequest,
} from '../types/domain';
export class IpcError extends Error {
  constructor(public readonly domain: DomainError) {
    super(domain.safeMessage);
  }
}
export async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    const domain = error as DomainError;
    throw new IpcError(
      domain?.code ? domain : { code: 'IPC_FAILURE', messageKey: 'error.ipc', safeMessage: 'Local IPC failed.' },
    );
  }
}
export const ipc = {
  analyzePaths: (paths: string[]) => call<FileAsset[]>('analyze_paths', { paths }),
  listCapabilities: () => call<Capability[]>('list_capabilities'),
  detectAdapters: async () => {
    const [adapters, ids] = await Promise.all([call<Adapter[]>('detect_adapters'), call<string[]>('tool_status')]);
    if (Array.isArray(ids))
      adapters.push({
        id: 'docupilot',
        status: ids.length ? 'available' : 'error',
        capabilities: ids,
        safeCommand: '',
        checkedAt: new Date().toISOString(),
      });
    return adapters;
  },
  listJobs: () => call<Job[]>('list_jobs'),
  getJob: (id: string) => call<Job>('get_job', { id }),
  pauseJob: (id: string) => call<Job>('pause_job', { id }),
  resumeJob: (id: string) => call<Job>('resume_job', { id }),
  cancelJob: (id: string) => call<Job>('cancel_job', { id }),
  retryJob: (id: string) => call<Job>('retry_job', { id }),
  rollbackJob: (id: string) => call<Job>('rollback_job', { id }),
  createConversionJob: (request: TxtToDocxRequest) => call<Job>('create_conversion_job', { request }),
  inspectExternalPdfProvider: (path: string) =>
    call<ExternalPdfProviderSelection>('inspect_external_pdf_provider', { path }),
  configureExternalPdfProvider: (selection: ExternalPdfProviderSelection) =>
    call<void>('configure_external_pdf_provider', { selection }),
  getSettings: () => call<Settings>('get_settings'),
  saveSettings: (settings: Settings) => call<Settings>('save_settings', { settings }),
  openOutputDirectory: () => call<void>('open_output_directory'),
  openJobOutputDirectory: (jobId: string) => call<void>('open_job_output_directory', { jobId }),
};
