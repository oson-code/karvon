import { FileTextOutlined } from '@ant-design/icons'
import { Button, Empty } from 'antd'
import { useTranslation } from 'react-i18next'
import { useNavigate } from 'react-router-dom'
import { ProblemAlert } from '~components/problem'
import { useAction } from '~hooks/action'
import { usePageStatus } from '~hooks/status'
import ModeCard from '~modules/home/containers/mode-card'
import ProfileSummary from '~modules/home/containers/profile-summary'
import ProxyCard from '~modules/home/containers/proxy-card'
import TunCard from '~modules/home/containers/tun-card'
import { api } from '~services/api'

const FirstProfile = () => {
  const { t } = useTranslation()
  const navigate = useNavigate()
  return (
    <Empty className="pt-24" image={<FileTextOutlined className="text-6xl opacity-40" />} description={t('home.empty')}>
      <Button type="primary" onClick={() => void navigate('/profiles')}>
        {t('profile.add')}
      </Button>
    </Empty>
  )
}

const HomeContainer = () => {
  const { engine, active } = usePageStatus()
  const retry = useAction(api.retry)

  if (active === null) return <FirstProfile />
  return (
    <div className="flex flex-col gap-4">
      {engine.state === 'failed' && (
        <ProblemAlert problem={engine.problem} onRetry={() => retry.mutate()} isRetrying={retry.isPending} />
      )}
      <ProxyCard />
      <TunCard />
      <ModeCard />
      <ProfileSummary />
    </div>
  )
}

export default HomeContainer
