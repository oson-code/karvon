import { ApiOutlined, FileTextOutlined, HomeOutlined, SettingOutlined } from '@ant-design/icons'
import { Layout, Menu, Spin, theme } from 'antd'
import { useEffect } from 'react'
import { useTranslation } from 'react-i18next'
import { Outlet, useLocation, useNavigate } from 'react-router-dom'
import { ProblemAlert } from '~components/problem'
import { useStatus } from '~hooks/status'
import { api } from '~services/api'
import { useLanguageStore } from '~store/lang-store'

const pages = [
  { key: '/home', icon: <HomeOutlined />, text: 'menu.home' },
  { key: '/proxies', icon: <ApiOutlined />, text: 'menu.proxies' },
  { key: '/profiles', icon: <FileTextOutlined />, text: 'menu.profiles' },
  { key: '/settings', icon: <SettingOutlined />, text: 'menu.settings' },
]

/** Every page needs the app's status, so none is shown without it. */
const Content = () => {
  const { data, error } = useStatus()
  if (data) return <Outlet context={data} />
  return error ? <ProblemAlert problem={error} /> : <Spin />
}

const MainLayout = () => {
  const { t } = useTranslation()
  const { token } = theme.useToken()
  const { pathname } = useLocation()
  const navigate = useNavigate()
  const { language } = useLanguageStore()

  useEffect(() => {
    api.setLanguage(language).catch((error: unknown) => console.warn('tray language', error))
  }, [language])

  return (
    <Layout className="h-full">
      <Layout.Sider theme="light" width={208} style={{ borderInlineEnd: `1px solid ${token.colorBorderSecondary}` }}>
        <div className="px-6 py-5 text-lg font-semibold" style={{ color: token.colorPrimary }}>
          Karvon
        </div>
        <Menu
          mode="inline"
          selectedKeys={[pathname]}
          onClick={({ key }) => void navigate(key)}
          items={pages.map(({ key, icon, text }) => ({ key, icon, label: t(text) }))}
          style={{ borderInlineEnd: 'none' }}
        />
      </Layout.Sider>
      <Layout.Content className="overflow-auto p-6">
        <div className="mx-auto max-w-4xl">
          <Content />
        </div>
      </Layout.Content>
    </Layout>
  )
}

export default MainLayout
