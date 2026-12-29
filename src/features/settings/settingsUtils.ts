import type { DomainError, Settings } from '../../types/domain';

export function restoreSafeValue(error: DomainError): Settings | null {
  const value = error.details?.restoreSafeValue;
  if (!value || typeof value !== 'object' || Array.isArray(value)) return null;
  const candidate = value as Partial<Settings>;
  return typeof candidate.language === 'string' &&
    typeof candidate.theme === 'string' &&
    typeof candidate.outputDirectory === 'string' &&
    typeof candidate.concurrency === 'number' &&
    typeof candidate.adapterPaths === 'object' &&
    Array.isArray(candidate.ocrPackages)
    ? (candidate as Settings)
    : null;
}
