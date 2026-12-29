import { Button, Card, Typography } from 'antd'
import { useTranslation } from 'react-i18next'
import { useNavigate } from 'react-router-dom'
import Usage from '~components/usage'
import { usePageStatus } from '~hooks/status'

const ProfileSummary = () => {
  const { t } = useTranslation()
  const navigate = useNavigate()
  const { profiles, active } = usePageStatus()
  const profile = profiles.find(({ id }) => id === active)
  if (!profile) return null

  return (
    <Card>
      <div className="flex items-center justify-between gap-6">
        <div className="min-w-0">
          <Typography.Text type="secondary">{t('profile.active')}</Typography.Text>
          <Typography.Title level={5} ellipsis className="!mt-0 !mb-0">
            {profile.name}
          </Typography.Title>
        </div>
        <Button onClick={() => void navigate('/proxies')}>{t('home.choose')}</Button>
      </div>
      {profile.usage && (
        <div className="mt-3">
          <Usage usage={profile.usage} />
        </div>
      )}
    </Card>
  )
}

export default ProfileSummary
