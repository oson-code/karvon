import { create } from 'zustand'

/** Why TUN cannot be turned on until the user lets Karvon install something. */
export type HelperNeed = 'helper-missing' | 'helper-outdated'

export const isHelperNeed = (code: string): code is HelperNeed =>
  code === 'helper-missing' || code === 'helper-outdated'

type HelperStore = {
  /** What the user is asked about right now. */
  need: HelperNeed | null
  ask: (need: HelperNeed) => void
  close: () => void
}

export const useHelperStore = create<HelperStore>()((set) => ({
  need: null,
  ask: (need) => set({ need }),
  close: () => set({ need: null }),
}))
