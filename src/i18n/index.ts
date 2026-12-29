import { initialLocale, translations, type Locale, type TranslationKey } from './translations';
export const t = (locale: Locale, key: TranslationKey): string => translations[locale][key];
export { translations, type Locale, type TranslationKey };
export { initialLocale };
