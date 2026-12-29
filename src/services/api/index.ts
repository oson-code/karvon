import { invoke } from '@tauri-apps/api/core'
import type { Texts } from '~services/i18n/languages'
import type { Group, Mode, Status } from './types'

export type * from './types'

/** A command that only does something answers with `null`. */
const run = (command: string, input?: Record<string, unknown>) => invoke<null>(command, input)

/** Every command of the app. A failed one throws a `Problem`. */
export const api = {
  status: () => invoke<Status>('status'),
  groups: () => invoke<Group[]>('groups'),
  subscribe: (link: string) => run('subscribe', { link }),
  importProfile: (name: string, text: string) => run('import_profile', { name, text }),
  updateProfile: (id: number) => run('update_profile', { id }),
  activateProfile: (id: number) => run('activate_profile', { id }),
  renameProfile: (id: number, name: string) => run('rename_profile', { id, name }),
  removeProfile: (id: number) => run('remove_profile', { id }),
  setMode: (mode: Mode) => run('set_mode', { mode }),
  turnProxyOn: () => run('turn_proxy_on'),
  turnProxyOff: () => run('turn_proxy_off'),
  turnTunOn: () => run('turn_tun_on'),
  turnTunOff: () => run('turn_tun_off'),
  hasHelper: () => invoke<boolean>('has_helper'),
  installHelper: () => run('install_helper'),
  removeHelper: () => run('remove_helper'),
  retry: () => run('retry'),
  select: (group: string, member: string) => run('select', { group, member }),
  testGroup: (group: string) => run('test_group', { group }),
  engineVersion: () => invoke<string>('engine_version'),
  addedLanguages: () => invoke<Record<string, Texts>>('added_languages'),
  setLanguage: (language: string) => run('set_language', { language }),
  minimize: () => run('minimize'),
  quit: () => run('quit'),
}

/** What the app tells the window by itself. */
export const events = { status: 'status', problem: 'problem', closeAsked: 'close-asked' } as const

export const keys = {
  status: ['status'],
  groups: ['groups'],
  engineVersion: ['engine-version'],
  helper: ['helper'],
} as const
