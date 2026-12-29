import i18n from 'i18next'
import { initReactI18next } from 'react-i18next'
import { useLanguageStore } from '~store/lang-store'
import { FALLBACK, languages } from './languages'

void i18n.use(initReactI18next).init({
  lng: useLanguageStore.getState().language,
  fallbackLng: FALLBACK,
  resources: Object.fromEntries(Object.entries(languages).map(([code, texts]) => [code, { translation: texts }])),
  interpolation: { escapeValue: false }, // React already escapes
})

useLanguageStore.subscribe(({ language }) => void i18n.changeLanguage(language))

export default i18n
