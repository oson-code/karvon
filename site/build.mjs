// Builds the landing page into site/dist: one folder per file in site/locales.
//   node site/build.mjs
import { cp, mkdir, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'
import { caravan } from './caravan.mjs'

const DEFAULT_LANGUAGE = 'en'
const SITE = 'https://karvon.osoncode.uz/'

/** The published release that the download links lead to. */
const RELEASE = '0.1.0'
const RELEASES = 'https://github.com/oson-code/karvon/releases'
const linuxFiles = (deb, rpm) => [
  `Karvon_${RELEASE}_${deb}.deb`,
  `Karvon-${RELEASE}-1.${rpm}.rpm`,
  `Karvon_${RELEASE}_${deb === 'arm64' ? rpm : deb}.AppImage`,
]
/** System, then the text for each processor and its files. */
const DOWNLOADS = {
  macos: { apple: [`Karvon_${RELEASE}_aarch64.dmg`], intel: [`Karvon_${RELEASE}_x64.dmg`] },
  windows: { x64: [`Karvon_${RELEASE}_x64-setup.exe`], arm: [`Karvon_${RELEASE}_arm64-setup.exe`] },
  linux: { x64: linuxFiles('amd64', 'x86_64'), arm: linuxFiles('arm64', 'aarch64') },
}
const SYSTEMS = { macos: 'macOS', windows: 'Windows', linux: 'Linux' }

/** The road to the first stable release. Move `now` along, and mark finished stops `done`. */
const STOPS = [
  ['foundation', 'done'],
  ['protocols', 'done'],
  ['proxy', 'now'],
  ['tun', 'next'],
  ['insight', 'next'],
  ['release', 'next'],
]
const PROTOCOLS = [
  'Shadowsocks', 'VMess', 'VLESS', 'Trojan', 'Hysteria2', 'TUIC', 'AnyTLS', 'WireGuard', 'SSH', 'Tailscale', 'SOCKS5',
  'HTTP', 'Hysteria 1', 'ShadowsocksR', 'Snell', 'Mieru',
]

const root = fileURLToPath(new URL('.', import.meta.url))
const escape = (text) => text.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c])

const lookup = (texts, language) => (key) => {
  const text = key.split('.').reduce((node, part) => node?.[part], texts)
  if (typeof text !== 'string') throw new Error(`site/locales/${language}.json has no text for "${key}"`)
  return escape(text)
}

const folder = (language) => (language === DEFAULT_LANGUAGE ? '' : `${language}/`)

const languageLinks = (locales, current, base) =>
  Object.entries(locales)
    .map(([code, texts]) => {
      const state = code === current ? ' aria-current="page"' : ''
      return `<a href="${base}${folder(code) || './'}" lang="${code}" hreflang="${code}"${state}>${escape(texts.language)}</a>`
    })
    .join('')

const alternates = (locales) =>
  Object.keys(locales)
    .map((code) => `<link rel="alternate" hreflang="${code}" href="${SITE}${folder(code)}">`)
    .join('\n    ')

const stops = (t) =>
  STOPS.map(
    ([key, state]) => `<li class="stop ${state}"${state === 'now' ? ' aria-current="step"' : ''}>
            <p class="state">${t(`road.${state}`)}</p>
            <h3>${t(`road.stops.${key}.title`)}</h3>
            <p>${t(`road.stops.${key}.text`)}</p>
          </li>`,
  ).join('\n          ')

const downloads = (t) =>
  Object.entries(DOWNLOADS)
    .map(([system, processors]) => {
      const rows = Object.entries(processors).map(([processor, files]) => {
        const name = t(`download.processors.${processor}`)
        const links = files.map((file) => {
          const format = file.slice(file.lastIndexOf('.'))
          const address = `${RELEASES}/download/v${RELEASE}/${file}`
          return `<a href="${address}" aria-label="${SYSTEMS[system]}, ${name}, ${format}">${format}</a>`
        })
        return `<li><span>${name}</span><span class="files">${links.join('')}</span></li>`
      })
      return `<div class="system">
              <h3>${SYSTEMS[system]}</h3>
              <ul>${rows.join('')}</ul>
              <p>${t(`download.${system}`)}</p>
            </div>`
    })
    .join('\n            ')

const list = (names) => names.map((name) => `<li>${escape(name)}</li>`).join('')

const render = (template, locales, language) => {
  const t = lookup(locales[language], language)
  const base = language === DEFAULT_LANGUAGE ? '' : '../'
  const blocks = {
    LANG: language,
    BASE: base,
    SITE,
    URL: `${SITE}${folder(language)}`,
    ALTERNATES: alternates(locales),
    LANGUAGES: languageLinks(locales, language, base),
    CARAVAN: caravan(),
    STOPS: stops(t),
    DOWNLOADS: downloads(t),
    RELEASE,
    RELEASE_PAGE: `${RELEASES}/tag/v${RELEASE}`,
    PROTOCOLS: list(PROTOCOLS),
  }
  return template.replace(/\{\{([\w.]+)\}\}/g, (_, key) => blocks[key] ?? t(key))
}

const readLocales = async () => {
  const files = (await readdir(`${root}locales`)).filter((file) => file.endsWith('.json')).sort()
  const entries = files.map(async (file) => [
    file.replace('.json', ''),
    JSON.parse(await readFile(`${root}locales/${file}`, 'utf8')),
  ])
  return Object.fromEntries(await Promise.all(entries))
}

const [template, locales] = await Promise.all([readFile(`${root}template.html`, 'utf8'), readLocales()])
await rm(`${root}dist`, { recursive: true, force: true })
await cp(`${root}assets`, `${root}dist/assets`, { recursive: true })
await cp(`${root}../icons/logo.png`, `${root}dist/assets/logo.png`)
await cp(`${root}../src-tauri/icons/128x128.png`, `${root}dist/assets/icon.png`)
for (const language of Object.keys(locales)) {
  await mkdir(`${root}dist/${folder(language)}`, { recursive: true })
  await writeFile(`${root}dist/${folder(language)}index.html`, render(template, locales, language))
}
console.log(`built ${Object.keys(locales).join(', ')} into site/dist`)
