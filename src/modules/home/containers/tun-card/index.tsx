import { Card, Switch, Typography } from 'antd'
import { useTranslation } from 'react-i18next'
import { useAction } from '~hooks/action'
import { usePageStatus } from '~hooks/status'
import { api } from '~services/api'

const TunCard = () => {
  const { t } = useTranslation()
  const { engine, tun } = usePageStatus()
  const change = useAction((on: boolean) => (on ? api.turnTunOn() : api.turnTunOff()))
  const isOn = tun === 'on'

  if (tun === 'unsupported') return null
  return (
    <Card>
      <div className="flex items-center justify-between gap-6">
        <div>
          <Typography.Title level={4} className="!mb-1">
            {t('tun.title')}
          </Typography.Title>
          <Typography.Text type="secondary">{t(isOn ? 'tun.on' : 'tun.off')}</Typography.Text>
        </div>
        <Switch
          aria-label={t('tun.title')}
          checked={isOn}
          loading={change.isPending || engine.state === 'starting'}
          disabled={engine.state !== 'running'}
          onChange={(on) => change.mutate(on)}
        />
      </div>
    </Card>
  )
}

export default TunCard
