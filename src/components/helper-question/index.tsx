import { Modal, Typography } from 'antd'
import { useTranslation } from 'react-i18next'
import { useAction } from '~hooks/action'
import { api, keys } from '~services/api'
import { queryClient } from '~services/query'
import { useHelperStore } from '~store/helper-store'

/** Explains the helper before the system asks for a password, then turns TUN on with it. */
const HelperQuestion = () => {
  const { t } = useTranslation()
  const { need, close } = useHelperStore()
  const install = useAction(async () => {
    await api.installHelper()
    close()
    await queryClient.invalidateQueries({ queryKey: keys.helper })
    await api.turnTunOn()
  })

  return (
    <Modal
      open={need !== null}
      title={t(need === 'helper-outdated' ? 'helper.update.title' : 'helper.install.title')}
      okText={t(need === 'helper-outdated' ? 'action.update' : 'action.install')}
      cancelText={t('action.cancel')}
      confirmLoading={install.isPending}
      cancelButtonProps={{ disabled: install.isPending }}
      closable={!install.isPending}
      maskClosable={false}
      keyboard={!install.isPending}
      onOk={() => install.mutate()}
      onCancel={close}
    >
      <Typography.Paragraph>
        {t(need === 'helper-outdated' ? 'helper.update.text' : 'helper.install.text')}
      </Typography.Paragraph>
      <Typography.Text type="secondary">{t('helper.password')}</Typography.Text>
    </Modal>
  )
}

export default HelperQuestion
