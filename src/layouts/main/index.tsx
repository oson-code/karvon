import { HomeOutlined } from '@ant-design/icons'
import { invoke } from '@tauri-apps/api/core'
import { Layout, Menu, theme } from 'antd'
import { useEffect } from 'react'
import { useTranslation } from 'react-i18next'
import { Outlet, useLocation, useNavigate } from 'react-router-dom'
import { useLanguageStore } from '~store/lang-store'

const MainLayout = () => {
  const { t } = useTranslation()
  const { token } = theme.useToken()
  const { pathname } = useLocation()
  const navigate = useNavigate()
  const { language } = useLanguageStore()

  useEffect(() => {
    invoke('set_language', { language }).catch((error: unknown) => console.warn('tray language', error))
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
          items={[{ key: '/home', icon: <HomeOutlined />, label: t('menu.home') }]}
          style={{ borderInlineEnd: 'none' }}
        />
      </Layout.Sider>
      <Layout.Content className="overflow-auto p-6">
        <Outlet />
      </Layout.Content>
    </Layout>
  )
}

export default MainLayout
