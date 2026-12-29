import { create } from 'zustand';
import { initialLocale, type Locale } from '../i18n';
export type Section = 'home' | 'convert' | 'forms' | 'clean' | 'read' | 'compare' | 'history' | 'settings';
interface Session {
  section: Section;
  locale: Locale;
  sidebarCollapsed: boolean;
  queueOpen: boolean;
  setSection: (section: Section) => void;
  setLocale: (locale: Locale) => void;
  toggleSidebar: () => void;
  setQueueOpen: (open: boolean) => void;
  selectedRoot: string | null;
  setSelectedRoot: (path: string | null) => void;
}
export const useSession = create<Session>((set) => ({
  section: 'home',
  locale: initialLocale(),
  sidebarCollapsed: false,
  queueOpen: false,
  setSection: (section) => set({ section }),
  setLocale: (locale) => set({ locale }),
  toggleSidebar: () => set((state) => ({ sidebarCollapsed: !state.sidebarCollapsed })),
  setQueueOpen: (queueOpen) => set({ queueOpen }),
  selectedRoot: null,
  setSelectedRoot: (selectedRoot) => set({ selectedRoot }),
}));
