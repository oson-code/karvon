import { Progress, Typography } from 'antd'
import { useTranslation } from 'react-i18next'
import type { Usage as UsageData } from '~services/api'
import { useLanguageStore } from '~store/lang-store'
import { formatBytes, formatDay } from '~utils/format'

const ALMOST_FULL = 90

/** How much of a subscription is used up, and when it ends. */
const Usage = ({ usage }: { usage: UsageData }) => {
  const { t } = useTranslation()
  const { language } = useLanguageStore()
  const { used, total, expires } = usage
  const bytes = (count: number) => formatBytes(count, language)
  const percent = total ? Math.min((used / total) * 100, 100) : 0

  return (
    <div>
      {total !== null && (
        <Progress percent={percent} showInfo={false} size="small" status={percent >= ALMOST_FULL ? 'exception' : 'normal'} />
      )}
      <Typography.Text type="secondary" className="flex flex-wrap justify-between gap-x-4 text-xs">
        <span>{total === null ? bytes(used) : `${bytes(used)} / ${bytes(total)}`}</span>
        {expires !== null && <span>{t('profile.expires', { day: formatDay(expires, language) })}</span>}
      </Typography.Text>
    </div>
  )
}

export default Usage
