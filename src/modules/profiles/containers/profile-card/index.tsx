import { DeleteOutlined, ReloadOutlined } from '@ant-design/icons'
import { Button, Card, Popconfirm, Tag, Tooltip, Typography } from 'antd'
import { useTranslation } from 'react-i18next'
import Usage from '~components/usage'
import { useAction } from '~hooks/action'
import { api, type Profile } from '~services/api'
import { useLanguageStore } from '~store/lang-store'
import { formatTime } from '~utils/format'

type ProfileCardProps = { profile: Profile; isActive: boolean }

const ProfileCard = ({ profile, isActive }: ProfileCardProps) => {
  const { t } = useTranslation()
  const { language } = useLanguageStore()
  const { id, name, host, usage, updated } = profile
  const activate = useAction(api.activateProfile)
  const update = useAction(api.updateProfile)
  const remove = useAction(api.removeProfile)
  const rename = useAction((text: string) => api.renameProfile(id, text))

  const saveName = (text: string) => {
    const changed = text.trim()
    if (changed && changed !== name) rename.mutate(changed)
  }

  return (
    <Card size="small">
      <div className="flex items-center justify-between gap-4">
        <div className="min-w-0 flex-1">
          <Typography.Title
            level={5}
            ellipsis
            className="!mt-0 !mb-0"
            editable={{ onChange: saveName, tooltip: t('action.rename'), maxLength: 80, triggerType: ['icon'] }}
          >
            {name}
          </Typography.Title>
          <Typography.Text type="secondary" className="text-xs">
            {host ?? t('profile.local')} · {t('profile.updated', { time: formatTime(updated, language) })}
          </Typography.Text>
        </div>
        <div className="flex shrink-0 items-center gap-1">
          {isActive ? (
            <Tag color="success">{t('profile.active')}</Tag>
          ) : (
            <Button size="small" loading={activate.isPending} onClick={() => activate.mutate(id)}>
              {t('action.use')}
            </Button>
          )}
          {host !== null && (
            <Tooltip title={t('action.update')}>
              <Button
                type="text"
                icon={<ReloadOutlined />}
                aria-label={t('action.update')}
                loading={update.isPending}
                onClick={() => update.mutate(id)}
              />
            </Tooltip>
          )}
          <Popconfirm
            title={t('profile.confirmRemove')}
            okText={t('action.remove')}
            cancelText={t('action.cancel')}
            okButtonProps={{ danger: true }}
            onConfirm={() => remove.mutateAsync(id).catch(() => undefined)}
          >
            <Button type="text" danger icon={<DeleteOutlined />} aria-label={t('action.remove')} />
          </Popconfirm>
        </div>
      </div>
      {usage && (
        <div className="mt-2">
          <Usage usage={usage} />
        </div>
      )}
    </Card>
  )
}

export default ProfileCard
