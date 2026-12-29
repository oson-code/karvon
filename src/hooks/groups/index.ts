import { useQuery } from '@tanstack/react-query'
import { api, type Group, keys, type Problem } from '~services/api'

/** Groups that test their nodes can switch at any time without telling anyone. */
const REFRESH = 5000

export const useGroups = (isRunning: boolean) =>
  useQuery<Group[], Problem>({
    queryKey: keys.groups,
    queryFn: api.groups,
    enabled: isRunning,
    refetchInterval: REFRESH,
  })
