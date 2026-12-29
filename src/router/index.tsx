import { Navigate, Route, Routes } from 'react-router-dom'
import MainLayout from '~layouts/main'
import HomePage from '~modules/home/pages/home'
import ProfilesPage from '~modules/profiles/pages/profiles'
import ProxiesPage from '~modules/proxies/pages/proxies'
import SettingsPage from '~modules/settings/pages/settings'

const Router = () => (
  <Routes>
    <Route element={<MainLayout />}>
      <Route path="/home" element={<HomePage />} />
      <Route path="/proxies" element={<ProxiesPage />} />
      <Route path="/profiles" element={<ProfilesPage />} />
      <Route path="/settings" element={<SettingsPage />} />
      <Route path="*" element={<Navigate to="/home" replace />} />
    </Route>
  </Routes>
)

export default Router
