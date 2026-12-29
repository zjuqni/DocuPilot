import type { Adapter, Capability } from '../../types/domain';
import { isExecutableRoute } from '../../app/availability';
export function safeDisplayName(path: string): string {
  return path.split(/[\\/]/u).filter(Boolean).at(-1) ?? path;
}
export function capabilityCounts(capabilities: Capability[], adapters: Adapter[]) {
  const available = capabilities.filter((c) => isExecutableRoute(c.id, adapters)).length;
  const error = adapters.find((a) => a.id === 'docupilot')?.status === 'error' ? capabilities.length : 0;
  return { available, 'requires-installation': capabilities.length - available - error, error };
}
