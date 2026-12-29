const UNITS = ['B', 'KB', 'MB', 'GB', 'TB', 'PB']
const STEP = 1024

/** Writes a number of bytes the way data plans do, such as `1.5 GB`. */
export const formatBytes = (bytes: number, language: string): string => {
  const power = bytes < 1 ? 0 : Math.min(Math.floor(Math.log(bytes) / Math.log(STEP)), UNITS.length - 1)
  const amount = new Intl.NumberFormat(language, { maximumFractionDigits: 1 }).format(bytes / STEP ** power)
  return `${amount} ${UNITS[power]}`
}

/** Writes a day given in seconds since 1970. */
export const formatDay = (seconds: number, language: string): string =>
  new Intl.DateTimeFormat(language, { dateStyle: 'medium' }).format(seconds * 1000)

/** Writes a day and time given in seconds since 1970. */
export const formatTime = (seconds: number, language: string): string =>
  new Intl.DateTimeFormat(language, { dateStyle: 'medium', timeStyle: 'short' }).format(seconds * 1000)
