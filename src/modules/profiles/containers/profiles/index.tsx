import { useTranslation } from 'react-i18next'
import Notices from '~components/notices'
import { usePageStatus } from '~hooks/status'
import AddProfile from '~modules/profiles/containers/add-profile'
import ProfileCard from '~modules/profiles/containers/profile-card'
import { Typography } from 'antd'

const ProfilesContainer = () => {
  const { t } = useTranslation()
  const { profiles, active, report } = usePageStatus()

  return (
    <div className="flex flex-col gap-4">
      <AddProfile />
      {profiles.length === 0 && <Typography.Text type="secondary">{t('profile.empty')}</Typography.Text>}
      {profiles.map((profile) => (
        <ProfileCard key={profile.id} profile={profile} isActive={profile.id === active} />
      ))}
      <Notices report={report} />
    </div>
  )
}

export default ProfilesContainer
