import { QueryClient } from '@tanstack/react-query'

/** Commands are answered by the app itself, so asking again right away or after a failure is no use. */
export const queryClient = new QueryClient({
  defaultOptions: {
    queries: { retry: false, staleTime: Infinity, networkMode: 'always' },
    mutations: { networkMode: 'always' },
  },
})
