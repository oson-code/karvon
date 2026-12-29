import { Card, Descriptions, Select, Spin, Tag, Typography } from 'antd'
import { useTranslation } from 'react-i18next'
import { type EngineVersion, useEngineVersion } from '~hooks/engine'
import { languages } from '~services/i18n/languages'
import { useLanguageStore } from '~store/lang-store'

const languageOptions = Object.entries(languages).map(([value, texts]) => ({ value, label: String(texts.language) }))

const EngineStatus = ({ engine }: { engine: EngineVersion }) => {
  const { t } = useTranslation()
  if (engine.state === 'loading') return <Spin size="small" />
  if (engine.state === 'ready') return <>{engine.version}</>
  return (
    <Typography.Text type="danger">
      {t('home.engineError')}: {engine.reason}
    </Typography.Text>
  )
}

const HomeContainer = () => {
  const { t } = useTranslation()
  const { language, setLanguage } = useLanguageStore()
  const engine = useEngineVersion()

  return (
    <Card title={t('menu.home')}>
      <Descriptions
        column={1}
        items={[
          { key: 'status', label: t('status.title'), children: <Tag>{t('status.off')}</Tag> },
          { key: 'engine', label: t('home.engine'), children: <EngineStatus engine={engine} /> },
          {
            key: 'language',
            label: t('home.language'),
            children: (
              <Select
                aria-label={t('home.language')}
                className="w-40"
                value={language}
                options={languageOptions}
                onChange={setLanguage}
              />
            ),
          },
        ]}
      />
    </Card>
  )
}

export default HomeContainer
