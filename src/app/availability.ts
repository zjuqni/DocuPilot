import type { Section } from '../stores/session';
import type { Adapter } from '../types/domain';
export const executableSections = [
  'home',
  'convert',
  'forms',
  'clean',
  'read',
  'compare',
  'history',
  'settings',
] as const satisfies readonly Section[];
export const isExecutableSection = (section: Section) => executableSections.includes(section);
export function isExecutableRoute(id: string, adapters: Adapter[] = []) {
  const worker = adapters.find((a) => a.id === 'docupilot');
  return worker ? worker.capabilities.includes(id) : id === 'txt-to-docx';
}
export const routeExecutionStatus = (id: string, adapters: Adapter[] = []) =>
  isExecutableRoute(id, adapters) ? 'ready' : 'unavailable';
