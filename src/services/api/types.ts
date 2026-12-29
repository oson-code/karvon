// The same shapes as in `crates/karvon-core/src/session`.

export type Mode = 'rule' | 'global' | 'direct'

export type Problem = { code: string; detail: string }

export type EngineState =
  | { state: 'off' }
  | { state: 'starting' }
  | { state: 'running' }
  | { state: 'failed'; problem: Problem }

export type Usage = {
  used: number
  total: number | null
  /** Seconds since 1970. */
  expires: number | null
}

export type Profile = {
  id: number
  name: string
  /** The server that updates come from. A profile from a file has none. */
  host: string | null
  usage: Usage | null
  /** Seconds since 1970. */
  updated: number
}

/** Something in the profile that Karvon changed or left out. The other fields fill in the text. */
export type Notice = { code: string } & Record<string, string | number>

export type Status = {
  engine: EngineState
  system_proxy: boolean
  /** `unsupported` where Karvon cannot do this yet. */
  tun: 'unsupported' | 'off' | 'on'
  mode: Mode
  port: number
  profiles: Profile[]
  active: number | null
  report: Notice[]
}

export type Member = {
  name: string
  kind: string
  /** Milliseconds, 0 if there was no answer, `null` if it was never tested. */
  delay: number | null
}

export type Group = {
  name: string
  kind: string
  now: string | null
  selectable: boolean
  members: Member[]
}
