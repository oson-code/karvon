import { useQuery } from '@tanstack/react-query'
import { Card, Descriptions, Select, Spin } from 'antd'
import { useTranslation } from 'react-i18next'
import { useProblemText } from '~components/problem'
import { usePageStatus } from '~hooks/status'
import Helper from '~modules/settings/containers/helper'
import { api, keys, type Problem } from '~services/api'
import { languages } from '~services/i18n/languages'
import { useLanguageStore } from '~store/lang-store'

const EngineVersion = () => {
  const problemText = useProblemText()
  const { data, error } = useQuery<string, Problem>({ queryKey: keys.engineVersion, queryFn: api.engineVersion })
  if (error) return <>{problemText(error)}</>
  return <>{data ?? <Spin size="small" />}</>
}

const SettingsContainer = () => {
  const { t } = useTranslation()
  const { tun } = usePageStatus()
  const { language, setLanguage } = useLanguageStore()
  const options = Object.entries(languages).map(([value, texts]) => ({ value, label: String(texts.language ?? value) }))

  return (
    <Card>
      <Descriptions
        column={1}
        items={[
          {
            key: 'language',
            label: t('settings.language'),
            children: (
              <Select
                aria-label={t('settings.language')}
                className="w-40"
                value={language}
                options={options}
                onChange={setLanguage}
              />
            ),
          },
          { key: 'engine', label: t('settings.engine'), children: <EngineVersion /> },
          ...(tun === 'unsupported' ? [] : [{ key: 'helper', label: t('helper.title'), children: <Helper /> }]),
        ]}
      />
    </Card>
  )
}

export default SettingsContainer
