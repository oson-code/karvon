import { Navigate, Route, Routes } from 'react-router-dom'
import MainLayout from '~layouts/main'
import HomePage from '~modules/home/pages/home'

const Router = () => (
  <Routes>
    <Route element={<MainLayout />}>
      <Route path="/home" element={<HomePage />} />
      <Route path="*" element={<Navigate to="/home" replace />} />
    </Route>
  </Routes>
)

export default Router
