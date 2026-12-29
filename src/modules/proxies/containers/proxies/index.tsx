import { Collapse, Empty, Spin, Tag, Typography } from 'antd'
import { useTranslation } from 'react-i18next'
import { ProblemAlert } from '~components/problem'
import { useGroups } from '~hooks/groups'
import { usePageStatus } from '~hooks/status'
import Group, { TestButton } from '~modules/proxies/containers/group'
import type { Group as GroupData } from '~services/api'

const Title = ({ group }: { group: GroupData }) => (
  <div className="flex min-w-0 items-center gap-2">
    <Typography.Text strong ellipsis>
      {group.name}
    </Typography.Text>
    <Tag bordered={false}>{group.kind}</Tag>
    <Typography.Text type="secondary" ellipsis>
      {group.now}
    </Typography.Text>
  </div>
)

const ProxiesContainer = () => {
  const { t } = useTranslation()
  const { engine } = usePageStatus()
  const { data: groups, error } = useGroups(engine.state === 'running')

  if (engine.state === 'failed') return <ProblemAlert problem={engine.problem} />
  if (engine.state === 'off') return <Empty className="pt-24" description={t('home.empty')} />
  if (error) return <ProblemAlert problem={error} />
  if (!groups) return <Spin />
  return (
    <Collapse
      destroyOnHidden
      defaultActiveKey={groups.slice(0, 1).map(({ name }) => name)}
      items={groups.map((group) => ({
        key: group.name,
        label: <Title group={group} />,
        extra: <TestButton group={group.name} />,
        children: <Group group={group} />,
      }))}
    />
  )
}

export default ProxiesContainer
