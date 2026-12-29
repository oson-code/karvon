import { useQuery } from '@tanstack/react-query'
import { useOutletContext } from 'react-router-dom'
import { api, keys, type Problem, type Status } from '~services/api'

/** What the app is doing. `Live` replaces it whenever something changes. */
export const useStatus = () => useQuery<Status, Problem>({ queryKey: keys.status, queryFn: api.status })

/** The same inside a page, where the layout has already waited for it. */
export const usePageStatus = () => useOutletContext<Status>()
