import { Collapse, List } from 'antd'
import { useTranslation } from 'react-i18next'
import type { Notice } from '~services/api'

/** Lists what Karvon changed in the active profile. */
const Notices = ({ report }: { report: Notice[] }) => {
  const { t } = useTranslation()
  if (report.length === 0) return null
  return (
    <Collapse
      size="small"
      items={[
        {
          key: 'report',
          label: `${t('notice.title')} (${report.length})`,
          children: (
            <List
              size="small"
              dataSource={report}
              pagination={report.length > 10 && { pageSize: 10, size: 'small', showSizeChanger: false }}
              renderItem={(notice) => (
                <List.Item className="break-words">{t([`notice.${notice.code}`, 'notice.unknown'], notice)}</List.Item>
              )}
            />
          ),
        },
      ]}
    />
  )
}

export default Notices
