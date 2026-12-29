import { invoke } from '@tauri-apps/api/core'
import { useEffect, useState } from 'react'

export type EngineVersion = { state: 'loading' } | { state: 'ready'; version: string } | { state: 'failed'; reason: string }

/** Asks the bundled engine for its version, which also proves that it can start. */
export const useEngineVersion = (): EngineVersion => {
  const [result, setResult] = useState<EngineVersion>({ state: 'loading' })

  useEffect(() => {
    invoke<string>('engine_version')
      .then((version) => setResult({ state: 'ready', version }))
      .catch((error: unknown) => setResult({ state: 'failed', reason: String(error) }))
  }, [])

  return result
}
