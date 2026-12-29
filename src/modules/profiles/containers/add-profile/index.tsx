import { UploadOutlined } from '@ant-design/icons'
import { Button, Card, Form, Input, Typography, Upload } from 'antd'
import { useTranslation } from 'react-i18next'
import { useAction } from '~hooks/action'
import { api } from '~services/api'

type Fields = { link: string }

const importFile = async (file: File) => api.importProfile(file.name.replace(/\.ya?ml$/i, ''), await file.text())

const AddProfile = () => {
  const { t } = useTranslation()
  const [form] = Form.useForm<Fields>()
  const subscribe = useAction(api.subscribe)
  const importing = useAction(importFile)

  const add = ({ link }: Fields) => subscribe.mutate(link.trim(), { onSuccess: () => form.resetFields() })

  return (
    <Card>
      <Typography.Title level={5} className="!mb-3">
        {t('profile.add')}
      </Typography.Title>
      <Form form={form} onFinish={add} className="flex gap-2">
        <Form.Item name="link" className="!mb-0 flex-1" rules={[{ required: true, whitespace: true, message: '' }]}>
          <Input aria-label={t('profile.link')} placeholder={t('profile.link')} disabled={subscribe.isPending} />
        </Form.Item>
        <Button type="primary" htmlType="submit" loading={subscribe.isPending}>
          {t('action.add')}
        </Button>
        <Upload
          accept=".yaml,.yml"
          showUploadList={false}
          beforeUpload={(file) => {
            importing.mutate(file)
            return Upload.LIST_IGNORE
          }}
        >
          <Button icon={<UploadOutlined />} loading={importing.isPending}>
            {t('profile.file')}
          </Button>
        </Upload>
      </Form>
    </Card>
  )
}

export default AddProfile
