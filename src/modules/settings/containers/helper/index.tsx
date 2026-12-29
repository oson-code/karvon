import { useQuery } from '@tanstack/react-query'
import { Button, Popconfirm, Spin } from 'antd'
import { useTranslation } from 'react-i18next'
import { useProblemText } from '~components/problem'
import { useAction } from '~hooks/action'
import { api, keys, type Problem } from '~services/api'
import { queryClient } from '~services/query'

/** Whether the helper for TUN is installed, and a way to remove it. */
const Helper = () => {
  const { t } = useTranslation()
  const problemText = useProblemText()
  const { data: isInstalled, error } = useQuery<boolean, Problem>({ queryKey: keys.helper, queryFn: api.hasHelper })
  const remove = useAction(async () => {
    await api.removeHelper()
    await queryClient.invalidateQueries({ queryKey: keys.helper })
  })

  if (error) return <>{problemText(error)}</>
  if (isInstalled === undefined) return <Spin size="small" />
  if (!isInstalled) return <>{t('helper.absent')}</>
  return (
    <span className="flex items-center gap-4">
      {t('helper.present')}
      <Popconfirm
        title={t('helper.confirmRemove')}
        okText={t('action.remove')}
        cancelText={t('action.cancel')}
        onConfirm={() => remove.mutate()}
      >
        <Button size="small" danger loading={remove.isPending}>
          {t('action.remove')}
        </Button>
      </Popconfirm>
    </span>
  )
}

export default Helper
