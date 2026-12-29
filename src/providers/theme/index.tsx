import { App, ConfigProvider, theme } from 'antd'
import { type ReactNode, useSyncExternalStore } from 'react'

const darkMode = window.matchMedia('(prefers-color-scheme: dark)')

const subscribe = (onChange: () => void) => {
  darkMode.addEventListener('change', onChange)
  return () => darkMode.removeEventListener('change', onChange)
}

const Theme = ({ children }: { children: ReactNode }) => {
  const isDark = useSyncExternalStore(subscribe, () => darkMode.matches)
  return (
    <ConfigProvider
      theme={{
        algorithm: isDark ? theme.darkAlgorithm : theme.defaultAlgorithm,
        token: { colorPrimary: isDark ? '#1FA2A6' : '#0E5456' },
        // The shade derived from a colour this dark is a muddy grey.
        components: { Menu: { itemSelectedBg: isDark ? '#12393B' : '#DFEDED' } },
      }}
    >
      <App className="h-full">{children}</App>
    </ConfigProvider>
  )
}

export default Theme
