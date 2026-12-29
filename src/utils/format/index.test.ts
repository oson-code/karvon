import { describe, expect, it } from 'vitest'
import { formatBytes } from '.'

describe('formatBytes', () => {
  it.each([
    [0, '0 B'],
    [1023, '1,023 B'],
    [1024, '1 KB'],
    [1.5 * 1024 ** 3, '1.5 GB'],
    [2000 * 1024 ** 5, '2,000 PB'],
  ])('writes %d as %s', (bytes, text) => {
    expect(formatBytes(bytes, 'en')).toBe(text)
  })
})
