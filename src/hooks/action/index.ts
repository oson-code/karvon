import { useMutation } from '@tanstack/react-query'
import type { Problem } from '~services/api'
import { useProblemNotice } from '~components/problem'

/** Runs a command and shows what went wrong. `isPending` is true until the app has answered. */
export const useAction = <Input = void>(command: (input: Input) => Promise<unknown>) => {
  const showProblem = useProblemNotice()
  return useMutation<unknown, Problem, Input>({ mutationFn: command, onError: showProblem })
}
