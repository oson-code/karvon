import i18n from 'i18next'
import { initReactI18next } from 'react-i18next'
import { api } from '~services/api'
import { useLanguageStore } from '~store/lang-store'
import { FALLBACK, languages } from './languages'

const loadAddedLanguages = async () => {
  try {
    Object.assign(languages, await api.addedLanguages())
  } catch (error) {
    console.warn('added languages', error)
  }
}

/** Has to finish before anything is shown. */
export const startI18n = async () => {
  await loadAddedLanguages()
  await i18n.use(initReactI18next).init({
    lng: useLanguageStore.getState().language,
    fallbackLng: FALLBACK,
    resources: Object.fromEntries(Object.entries(languages).map(([code, texts]) => [code, { translation: texts }])),
    interpolation: { escapeValue: false }, // React already escapes
  })
  useLanguageStore.subscribe(({ language }) => void i18n.changeLanguage(language))
}
