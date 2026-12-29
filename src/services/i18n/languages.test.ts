import { describe, expect, it } from 'vitest'
import { FALLBACK, languages, preferredLanguage, type Texts } from './languages'

const keys = (texts: Texts, prefix = ''): string[] =>
  Object.entries(texts).flatMap(([key, value]) =>
    typeof value === 'string' ? [`${prefix}${key}`] : keys(value, `${prefix}${key}.`),
  )

describe('language files', () => {
  it('include the three bundled languages', () => {
    expect(Object.keys(languages)).toEqual(expect.arrayContaining(['en', 'uz', 'ru']))
  })

  it.each(Object.keys(languages))('%s has exactly the same keys as English', (code) => {
    expect(keys(languages[code] ?? {}).sort()).toEqual(keys(languages[FALLBACK] ?? {}).sort())
  })
})

describe('preferredLanguage', () => {
  it('matches regional variants', () => {
    expect(preferredLanguage(['xx-XX', 'ru-RU'])).toBe('ru')
  })

  it('falls back to English', () => {
    expect(preferredLanguage(['xx-XX'])).toBe('en')
  })
})
