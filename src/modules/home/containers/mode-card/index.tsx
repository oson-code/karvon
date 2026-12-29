import { Card, Segmented, Typography } from 'antd'
import { useTranslation } from 'react-i18next'
import { useAction } from '~hooks/action'
import { usePageStatus } from '~hooks/status'
import { api, type Mode } from '~services/api'

const modes: Mode[] = ['rule', 'global', 'direct']

const ModeCard = () => {
  const { t } = useTranslation()
  const { mode } = usePageStatus()
  const change = useAction(api.setMode)

  return (
    <Card>
      <Typography.Title level={5} className="!mb-3">
        {t('mode.title')}
      </Typography.Title>
      <Segmented<Mode>
        block
        value={mode}
        disabled={change.isPending}
        options={modes.map((value) => ({ value, label: t(`mode.${value}`) }))}
        onChange={(value) => change.mutate(value)}
      />
      <Typography.Paragraph type="secondary" className="!mt-3 !mb-0">
        {t(`mode.about.${mode}`)}
      </Typography.Paragraph>
    </Card>
  )
}

export default ModeCard
