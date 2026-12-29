import { useSession } from '../stores/session';

const labels = {
  es: {
    stale: 'Los datos cambiaron. Revisa el formulario y vuelve a intentarlo.',
    unmatched: 'El perfil no tiene campos que coincidan con este formulario.',
    undo: 'Deshacer en esta página',
    redo: 'Rehacer en esta página',
    jump: 'Ir a página',
    loading: 'Abriendo imagen…',
    tooLarge: 'Retira alguna firma o usa PNG de menor peso.',
    noInk: 'La imagen está vacía. Dibuja una firma o elige otra imagen.',
    matches: 'Coincidencias',
    caseSensitive: 'Distinguir mayúsculas',
    undoStroke: 'Deshacer trazo',
    fit: 'Ajustar página',
    enlarge: 'Ampliar página',
  },
  en: {
    stale: 'Values changed. Check the form and try again.',
    unmatched: 'The profile has no fields matching this form.',
    undo: 'Undo on this page',
    redo: 'Redo on this page',
    jump: 'Go to page',
    loading: 'Opening image…',
    tooLarge: 'Remove a signature or use smaller PNG files.',
    noInk: 'The image is empty. Draw a signature or choose another image.',
    matches: 'Matches',
    caseSensitive: 'Match case',
    undoStroke: 'Undo stroke',
    fit: 'Fit page',
    enlarge: 'Enlarge page',
  },
} as const;
export const useEditorLabels = () => labels[useSession((s) => s.locale)];
