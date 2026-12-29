import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { HashRouter } from 'react-router-dom'
import Theme from '~providers/theme'
import Router from '~router'
import '~services/i18n'
import './index.css'

const root = document.getElementById('root')
if (!root) throw new Error('index.html has no #root element')

createRoot(root).render(
  <StrictMode>
    <HashRouter>
      <Theme>
        <Router />
      </Theme>
    </HashRouter>
  </StrictMode>,
)
