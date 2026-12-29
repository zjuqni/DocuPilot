export type JobStatus =
  'queued' | 'preparing' | 'running' | 'paused' | 'completed' | 'failed' | 'cancelled' | 'rolling_back' | 'rolled_back';
export interface DomainError {
  code: string;
  messageKey: string;
  safeMessage: string;
  details?: Record<string, unknown>;
}
export interface FileAsset {
  id: string;
  canonicalPath: string;
  name: string;
  extension: string;
  detectedMime: string;
  size: number;
  createdAt?: string;
  modifiedAt: string;
  hash: string;
  safeMetadata: Record<string, string>;
}
export interface Capability {
  id: string;
  displayNameKey: string;
  category: string;
  inputFormats: string[];
  outputFormats: string[];
  adapterId: string;
  fidelity: string;
  optionsSchema: Record<string, unknown>;
  requiredTools: string[];
  preflightChecks: string[];
  outputValidators: string[];
}
export interface Adapter {
  id: string;
  version?: string;
  path?: string;
  status: 'available' | 'requires-installation' | 'error';
  capabilities: string[];
  safeCommand: string;
  checkedAt: string;
}
export interface Job {
  id: string;
  kind: string;
  state: JobStatus;
  progress?: number;
  createdAt: string;
  updatedAt: string;
  error?: DomainError;
  rollbackAvailable: boolean;
  retryAvailable?: boolean;
}
export interface JobEvent {
  sequence: number;
  timestamp: string;
  level: 'info' | 'warning' | 'error';
  code: string;
  payload: Record<string, string>;
}
export interface Profile {
  id: string;
  name: string;
  encryptedValues: string;
  createdAt: string;
  updatedAt: string;
}
export interface DetectedField {
  page: number;
  rect: [number, number, number, number];
  fieldType: string;
  label: string;
  confidence: number;
  mappedValue?: string;
}
export interface CleanupPlan {
  id: string;
  root: string;
  summary: string;
  bytesRecoverable: number;
  state: string;
}
export interface CleanupAction {
  id: string;
  actionType: string;
  origin: string;
  destination?: string;
  reason: string;
  confidence: number;
  risk: string;
  reversible: boolean;
}
export interface RecoveryEntry {
  id: string;
  originalPath: string;
  recoveryPath: string;
  hash: string;
  size: number;
  jobId: string;
  state: string;
}
export interface ReaderDocument {
  id: string;
  pages: number;
  blocks: number;
  ocr: boolean;
  confidence?: number;
  headings: string[];
  bookmarks: string[];
}
export interface DiffResult {
  id: string;
  strategy: string;
  inputs: string[];
  filters: string[];
  statistics: Record<string, number>;
  changes: number;
}
export interface AuditEvent {
  id: string;
  action: string;
  timestamp: string;
  safeMetadata: Record<string, string>;
}
export interface Settings {
  language: 'es' | 'en';
  theme: 'dark' | 'light' | 'system';
  outputDirectory: string;
  namingPolicy: 'number' | 'ask' | 'skip';
  concurrency: number;
  recoveryDirectory: string;
  recoveryLimitMb: number;
  historyRetentionDays: number;
  temporaryRetentionDays: number;
  adapterPaths: Record<string, string>;
  whisperModel: string;
  voice: string;
  ocrPackages: string[];
  reducedMotion: boolean;
}
export type CollisionPolicy = 'fail' | 'replace_with_confirmed_backup';
export interface TxtToDocxOptions {
  preserveBlankLines: boolean;
  lineBreakMode: 'paragraph';
}
export interface TxtToDocxRequest {
  asset: FileAsset;
  outputDirectory: string;
  collision: CollisionPolicy;
  options: TxtToDocxOptions;
}
export interface ExternalPdfProviderHandshake {
  providerId: string;
  providerVersion: string;
}
export interface ExternalPdfProviderSelection {
  executablePath: string;
  handshake: ExternalPdfProviderHandshake;
  approved: boolean;
}
