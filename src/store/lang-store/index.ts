import { create } from 'zustand'
import { persist } from 'zustand/middleware'
import { preferredLanguage } from '~services/i18n/languages'

type LanguageStore = {
  language: string
  setLanguage: (language: string) => void
}

export const useLanguageStore = create<LanguageStore>()(
  persist(
    (set) => ({
      language: preferredLanguage(navigator.languages),
      setLanguage: (language) => set({ language }),
    }),
    { name: 'lang-store' },
  ),
)
