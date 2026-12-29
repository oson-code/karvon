export type Texts = { [key: string]: string | Texts }

const files = import.meta.glob<Texts>('../../../locales/*.json', { eager: true, import: 'default' })

/**
 * Every file in `locales/`, by language code. Adding a file is enough to add a language. Files the
 * user adds to the installed app join them at the start.
 */
export const languages: Record<string, Texts> = Object.fromEntries(
  Object.entries(files).map(([path, texts]) => [path.replace(/^.*\/|\.json$/g, ''), texts]),
)

export const FALLBACK = 'en'

/** Picks the first of the system's languages that we have, such as `ru` for `ru-RU`. */
export const preferredLanguage = (system: readonly string[]): string =>
  system.map((tag) => tag.split('-')[0] ?? '').find((code) => code in languages) ?? FALLBACK
