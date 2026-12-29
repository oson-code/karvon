import { ThunderboltOutlined } from '@ant-design/icons'
import { Button, theme, Tooltip, Typography } from 'antd'
import { useTranslation } from 'react-i18next'
import { useAction } from '~hooks/action'
import { api, type Group as GroupData, keys, type Member } from '~services/api'
import { queryClient } from '~services/query'

/** Milliseconds up to which a node feels fast, or at least usable. */
const FAST = 200
const USABLE = 600

const refresh = () => queryClient.invalidateQueries({ queryKey: keys.groups })

export const TestButton = ({ group }: { group: string }) => {
  const { t } = useTranslation()
  const test = useAction(api.testGroup)
  return (
    <Tooltip title={t('action.test')}>
      <Button
        type="text"
        size="small"
        icon={<ThunderboltOutlined />}
        aria-label={t('action.test')}
        loading={test.isPending}
        onClick={(event) => {
          event.stopPropagation() // the button sits on the header that opens and closes the group
          test.mutate(group, { onSettled: refresh })
        }}
      />
    </Tooltip>
  )
}

const Delay = ({ delay }: { delay: Member['delay'] }) => {
  const { t } = useTranslation()
  if (delay === null) return null
  if (delay === 0) return <Typography.Text type="danger">{t('proxies.timeout')}</Typography.Text>
  const type = delay <= FAST ? 'success' : delay <= USABLE ? 'warning' : 'danger'
  return <Typography.Text type={type}>{t('proxies.delay', { delay })}</Typography.Text>
}

type NodeProps = { member: Member; isChosen: boolean; isSelectable: boolean; onSelect: () => void }

const Node = ({ member, isChosen, isSelectable, onSelect }: NodeProps) => {
  const { token } = theme.useToken()
  return (
    <button
      type="button"
      aria-pressed={isChosen}
      disabled={!isSelectable}
      onClick={onSelect}
      className="flex min-w-0 flex-col gap-1 rounded-lg border px-3 py-2 text-start not-disabled:cursor-pointer"
      style={{
        borderColor: isChosen ? token.colorPrimary : token.colorBorderSecondary,
        background: isChosen ? token.colorPrimaryBg : token.colorBgContainer,
      }}
    >
      <Typography.Text ellipsis title={member.name}>
        {member.name}
      </Typography.Text>
      <span className="flex justify-between gap-2 text-xs">
        <Typography.Text type="secondary">{member.kind}</Typography.Text>
        <Delay delay={member.delay} />
      </span>
    </button>
  )
}

const Group = ({ group }: { group: GroupData }) => {
  const { t } = useTranslation()
  const select = useAction((member: string) => api.select(group.name, member))
  const chosen = select.isPending ? select.variables : group.now

  return (
    <div className="flex flex-col gap-3">
      {!group.selectable && <Typography.Text type="secondary">{t('proxies.automatic')}</Typography.Text>}
      <div className="grid grid-cols-[repeat(auto-fill,minmax(11rem,1fr))] gap-2">
        {group.members.map((member) => (
          <Node
            key={member.name}
            member={member}
            isChosen={member.name === chosen}
            isSelectable={group.selectable}
            onSelect={() => select.mutate(member.name, { onSettled: refresh })}
          />
        ))}
      </div>
    </div>
  )
}

export default Group
