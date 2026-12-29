import { Alert, App, Button, Typography } from 'antd'
import { useCallback } from 'react'
import { useTranslation } from 'react-i18next'
import type { Problem } from '~services/api'
import { isHelperNeed, useHelperStore } from '~store/helper-store'

/** Finds the translated text of a problem. */
export const useProblemText = () => {
  const { t } = useTranslation()
  return useCallback((problem: Problem) => t([`problem.${problem.code}`, 'problem.unknown']), [t])
}

/** The technical reason, for people who want to know more. */
const Detail = ({ problem }: { problem: Problem }) => (
  <Typography.Text type="secondary" className="text-xs break-words select-text">
    {problem.detail}
  </Typography.Text>
)

/** Shows a problem in the corner of the window, or asks for what would solve it. */
export const useProblemNotice = () => {
  const { notification } = App.useApp()
  const text = useProblemText()
  const askForHelper = useHelperStore((store) => store.ask)
  return useCallback(
    (problem: Problem) =>
      isHelperNeed(problem.code)
        ? askForHelper(problem.code)
        : notification.error({ message: text(problem), description: <Detail problem={problem} />, duration: 8 }),
    [notification, text, askForHelper],
  )
}

type ProblemAlertProps = { problem: Problem; onRetry?: () => void; isRetrying?: boolean }

/** Shows a problem for as long as it lasts. */
export const ProblemAlert = ({ problem, onRetry, isRetrying }: ProblemAlertProps) => {
  const { t } = useTranslation()
  const text = useProblemText()
  return (
    <Alert
      type="error"
      showIcon
      message={text(problem)}
      description={<Detail problem={problem} />}
      action={
        onRetry && (
          <Button size="small" loading={isRetrying} onClick={onRetry}>
            {t('action.retry')}
          </Button>
        )
      }
    />
  )
}
