import { listen } from '@tauri-apps/api/event'
import { Button, Modal } from 'antd'
import { type ReactNode, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import HelperQuestion from '~components/helper-question'
import { useProblemNotice } from '~components/problem'
import { api, events, keys, type Problem, type Status } from '~services/api'
import { queryClient } from '~services/query'

/** Calls `react` for every event until the component goes away. */
const useAppEvent = <Payload,>(event: string, react: (payload: Payload) => void) =>
  useEffect(() => {
    const stop = listen<Payload>(event, ({ payload }) => react(payload))
    return () => void stop.then((unlisten) => unlisten())
  }, [event, react])

const showStatus = (status: Status) => {
  queryClient.setQueryData(keys.status, status)
  void queryClient.invalidateQueries({ queryKey: keys.groups })
}

/** Asked where no tray icon could bring a hidden window back. */
const CloseQuestion = () => {
  const { t } = useTranslation()
  const [isOpen, setIsOpen] = useState(false)
  const [open] = useState(() => () => setIsOpen(true))
  useAppEvent(events.closeAsked, open)

  const minimize = () => {
    setIsOpen(false)
    void api.minimize()
  }

  return (
    <Modal
      open={isOpen}
      title={t('close.title')}
      onCancel={() => setIsOpen(false)}
      footer={[
        <Button key="quit" danger onClick={() => void api.quit()}>
          {t('tray.quit')}
        </Button>,
        <Button key="minimize" type="primary" onClick={minimize}>
          {t('close.minimize')}
        </Button>,
      ]}
    >
      {t('close.text')}
    </Modal>
  )
}

/** Brings everything the app reports by itself into the window. */
const Live = ({ children }: { children: ReactNode }) => {
  const showProblem = useProblemNotice()
  useAppEvent(events.status, showStatus)
  useAppEvent<Problem>(events.problem, showProblem)

  return (
    <>
      {children}
      <CloseQuestion />
      <HelperQuestion />
    </>
  )
}

export default Live
