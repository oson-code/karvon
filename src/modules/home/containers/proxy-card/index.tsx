import { Card, Switch, Typography } from 'antd'
import { useTranslation } from 'react-i18next'
import { useAction } from '~hooks/action'
import { usePageStatus } from '~hooks/status'
import { api } from '~services/api'

const ProxyCard = () => {
  const { t } = useTranslation()
  const { engine, port, system_proxy: isOn } = usePageStatus()
  const change = useAction((on: boolean) => (on ? api.turnProxyOn() : api.turnProxyOff()))
  const address = `127.0.0.1:${port}`

  return (
    <Card>
      <div className="flex items-center justify-between gap-6">
        <div>
          <Typography.Title level={4} className="!mb-1">
            {t('proxy.title')}
          </Typography.Title>
          <Typography.Text type="secondary">{t(isOn ? 'proxy.on' : 'proxy.off')}</Typography.Text>
        </div>
        <Switch
          aria-label={t('proxy.title')}
          checked={isOn}
          loading={change.isPending || engine.state === 'starting'}
          disabled={engine.state !== 'running'}
          onChange={(on) => change.mutate(on)}
        />
      </div>
      <Typography.Paragraph type="secondary" className="!mt-4 !mb-0">
        {t('proxy.manual')} <Typography.Text copyable>{address}</Typography.Text>
      </Typography.Paragraph>
    </Card>
  )
}

export default ProxyCard
